//! The file of a converted wallpaper: a header, then one packed block per
//! frame that holds only the difference to the frame before.

use crate::glyphs::Set;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::Path;
use windows::Win32::Storage::Compression::*;

/// Character and color number.
pub type Cell = [u8; 2];
/// Blue, green, red, unused. Entry 0 is the background.
pub type Palette = [[u8; 4]; 256];

const MAGIC: &[u8; 4] = b"LPW1";
const HEADER: u64 = 24 + 1024;
const MAX_CELLS: usize = 1 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Info {
    pub cell: (usize, usize),
    pub cols: usize,
    pub rows: usize,
    pub set: Set,
    pub fps: u8,
    /// One for a still picture.
    pub frames: u32,
}

fn planes(cells: &[Cell], before: &[Cell], out: &mut Vec<u8>) {
    out.clear();
    for i in 0..2 {
        out.extend(cells.iter().zip(before).map(|(a, b)| a[i] ^ b[i]));
    }
}

fn header(info: &Info, palette: &Palette) -> Vec<u8> {
    let mut h = MAGIC.to_vec();
    h.extend([
        info.cell.0 as u8,
        info.cell.1 as u8,
        info.set as u8,
        info.fps,
    ]);
    for n in [info.cols as u32, info.rows as u32, info.frames, 0] {
        h.extend(n.to_le_bytes());
    }
    h.extend(palette.as_flattened());
    h
}

/// Ask before the work starts, not when the file is written.
pub fn fits(cols: usize, rows: usize) -> io::Result<()> {
    if cols * rows > MAX_CELLS {
        return Err(io::Error::other(
            "Too many characters, choose larger letters.",
        ));
    }
    Ok(())
}

pub struct Writer {
    file: BufWriter<File>,
    packer: COMPRESSOR_HANDLE,
    info: Info,
    palette: Palette,
    before: Vec<Cell>,
    plain: Vec<u8>,
    packed: Vec<u8>,
}

impl Writer {
    pub fn new(path: &Path, info: Info, palette: Palette) -> io::Result<Self> {
        fits(info.cols, info.rows)?;
        let mut file = BufWriter::new(File::create(path)?);
        file.write_all(&header(&Info { frames: 0, ..info }, &palette))?;
        let mut packer = COMPRESSOR_HANDLE::default();
        unsafe { CreateCompressor(COMPRESS_ALGORITHM_XPRESS, None, &mut packer)? };
        Ok(Self {
            file,
            packer,
            info: Info { frames: 0, ..info },
            palette,
            before: vec![[0; 2]; info.cols * info.rows],
            plain: Vec::new(),
            // Room for frames that do not get smaller.
            packed: vec![0; info.cols * info.rows * 3 + 1024],
        })
    }

    pub fn add(&mut self, cells: &[Cell]) -> io::Result<()> {
        let mut length = 0;
        if self.info.frames == 0 || cells != self.before {
            planes(cells, &self.before, &mut self.plain);
            unsafe {
                Compress(
                    self.packer,
                    Some(self.plain.as_ptr().cast()),
                    self.plain.len(),
                    Some(self.packed.as_mut_ptr().cast()),
                    self.packed.len(),
                    &mut length,
                )?;
            }
        }
        self.file.write_all(&(length as u32).to_le_bytes())?;
        self.file.write_all(&self.packed[..length])?;
        self.before.copy_from_slice(cells);
        self.info.frames += 1;
        Ok(())
    }

    /// Only now the number of frames is known; without this the file is refused.
    pub fn finish(mut self) -> io::Result<u32> {
        self.file.seek(SeekFrom::Start(0))?;
        self.file.write_all(&header(&self.info, &self.palette))?;
        self.file.flush()?;
        self.file.get_ref().sync_all()?;
        Ok(self.info.frames)
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseCompressor(self.packer);
        }
    }
}

/// Reads one frame after the other and starts again after the last, so only
/// one frame is in memory.
pub struct Reader {
    file: BufReader<File>,
    unpacker: DECOMPRESSOR_HANDLE,
    pub info: Info,
    pub palette: Palette,
    next: u32,
    cells: Vec<Cell>,
    plain: Vec<u8>,
    packed: Vec<u8>,
}

fn bad(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("Damaged wallpaper file: {what}"),
    )
}

impl Reader {
    pub fn open(path: &Path) -> io::Result<Self> {
        let mut file = BufReader::new(File::open(path)?);
        let mut h = [0u8; HEADER as usize];
        file.read_exact(&mut h).map_err(|_| bad("too short"))?;
        let number = |at: usize| u32::from_le_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]);
        let info = Info {
            cell: (h[4].into(), h[5].into()),
            set: Set::from_number(h[6]).ok_or_else(|| bad("character set"))?,
            fps: h[7],
            cols: number(8) as usize,
            rows: number(12) as usize,
            frames: number(16),
        };
        let cells = info.cols.saturating_mul(info.rows);
        let sides = [info.cell.0, info.cell.1]
            .iter()
            .all(|s| (4..=64).contains(s));
        if &h[..4] != MAGIC || !sides || !(1..=60).contains(&info.fps) || info.frames == 0 {
            return Err(bad("header"));
        }
        if cells == 0 || cells > MAX_CELLS {
            return Err(bad("size"));
        }
        let mut palette = [[0; 4]; 256];
        palette.as_flattened_mut().copy_from_slice(&h[24..]);
        let mut unpacker = DECOMPRESSOR_HANDLE::default();
        unsafe { CreateDecompressor(COMPRESS_ALGORITHM_XPRESS, None, &mut unpacker)? };
        Ok(Self {
            file,
            unpacker,
            info,
            palette,
            next: 0,
            cells: vec![[0; 2]; cells],
            plain: vec![0; cells * 2],
            packed: Vec::new(),
        })
    }

    /// The frame `next` gave last.
    pub fn current(&self) -> &[Cell] {
        &self.cells
    }

    pub fn next(&mut self) -> io::Result<&[Cell]> {
        if self.next == self.info.frames {
            self.file.seek(SeekFrom::Start(HEADER))?;
            self.next = 0;
        }
        if self.next == 0 {
            self.cells.fill([0; 2]);
        }
        let mut length = [0; 4];
        self.file.read_exact(&mut length)?;
        let length = u32::from_le_bytes(length) as usize;
        if length > self.plain.len() * 2 + 1024 {
            return Err(bad("frame length"));
        }
        if length > 0 {
            self.packed.resize(length, 0);
            self.file.read_exact(&mut self.packed)?;
            let mut got = 0;
            unsafe {
                Decompress(
                    self.unpacker,
                    Some(self.packed.as_ptr().cast()),
                    length,
                    Some(self.plain.as_mut_ptr().cast()),
                    self.plain.len(),
                    Some(&mut got),
                )
                .map_err(|_| bad("frame"))?;
            }
            if got != self.plain.len() {
                return Err(bad("frame size"));
            }
            let (letters, colors) = self.plain.split_at(self.cells.len());
            let last = (self.info.set.count() - 1) as u8;
            for ((cell, letter), color) in self.cells.iter_mut().zip(letters).zip(colors) {
                *cell = [cell[0] ^ letter, cell[1] ^ color];
                if cell[0] > last {
                    return Err(bad("character"));
                }
            }
        }
        self.next += 1;
        Ok(&self.cells)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseDecompressor(self.unpacker);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frames() -> Vec<Vec<Cell>> {
        let mut seed = 7u32;
        let mut noise = move || {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 24) as u8
        };
        let first: Vec<Cell> = (0..77 * 31).map(|_| [noise() % 95, noise()]).collect();
        let mut third = first.clone();
        third[500] = [3, 9];
        vec![first.clone(), first, third]
    }

    fn write(path: &Path) -> Info {
        let info = Info {
            cell: (8, 16),
            cols: 77,
            rows: 31,
            set: Set::Ascii,
            fps: 15,
            frames: 3,
        };
        let mut palette = [[0; 4]; 256];
        palette[5] = [1, 2, 3, 0];
        let mut writer = Writer::new(path, info, palette).unwrap();
        frames().iter().for_each(|f| writer.add(f).unwrap());
        assert_eq!(writer.finish().unwrap(), 3);
        info
    }

    #[test]
    fn gives_back_what_was_written_and_loops() {
        let path = std::env::temp_dir().join(format!("lp-pack-{}.lpw", std::process::id()));
        let info = write(&path);
        let mut reader = Reader::open(&path).unwrap();
        assert_eq!((reader.info, reader.palette[5]), (info, [1, 2, 3, 0]));
        for _ in 0..3 {
            for frame in frames() {
                assert!(reader.next().unwrap() == frame);
            }
        }
        drop(reader);
        std::fs::remove_file(path).unwrap();
    }

    /// Every single damaged byte and every cut must give an error or a frame,
    /// never a crash.
    #[test]
    fn survives_damage() {
        let path = std::env::temp_dir().join(format!("lp-bad-{}.lpw", std::process::id()));
        write(&path);
        let good = std::fs::read(&path).unwrap();
        let mut errors = 0;
        let mut play = |bytes: &[u8]| {
            std::fs::write(&path, bytes).unwrap();
            let played =
                Reader::open(&path).and_then(|mut r| (0..4).try_for_each(|_| r.next().map(drop)));
            errors += u32::from(played.is_err());
        };
        for at in (0..24).chain((1040..good.len()).step_by(37)) {
            for value in [0, 0x7F, 0xFF] {
                let mut bytes = good.clone();
                bytes[at] = value;
                play(&bytes);
            }
        }
        for length in [0, 3, 24, 1048, 1050, good.len() - 1] {
            play(&good[..length]);
        }
        assert!(errors > 20, "only {errors} faults noticed");
        std::fs::remove_file(path).unwrap();
    }
}
