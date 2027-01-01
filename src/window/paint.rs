//! The preview: one thread paints it, and a video comes from a process of its own.

use super::*;

pub(super) struct Job {
    pub(super) source: Arc<Source>,
    pub(super) wall: Wall,
    pub(super) screen: (usize, usize),
    pub(super) dim: u32,
    pub(super) size: (usize, usize),
    /// Size of the original beside it; none if all screens are shown.
    pub(super) small: Option<(usize, usize)>,
    /// The film whose pictures are shown, if one plays or played.
    pub(super) film: Option<u64>,
}

/// What the painting thread gets.
pub(super) enum Message {
    /// One for the chosen screen, or one for each.
    Jobs(Vec<Option<Job>>),
    /// With the number of the film and the time in the video.
    Picture(u64, f64, Arc<Points>),
}

/// The video of the preview, read by its own limited process, which waits as long as
/// it is asked for nothing.
pub(super) struct Film {
    pub(super) number: u64,
    pub(super) path: PathBuf,
    pub(super) say: mpsc::Sender<String>,
    /// The last thing it was asked for.
    pub(super) said: String,
    pub(super) reel: Arc<Reel>,
}

#[derive(Default)]
pub(super) struct Reel {
    pub(super) child: Mutex<Option<Child>>,
    /// The picture that is seen, to pick colors from.
    pub(super) seen: Mutex<Option<Arc<Points>>>,
}

impl Film {
    pub(super) fn new(number: u64, path: PathBuf, jobs: mpsc::Sender<Message>) -> Self {
        let reel = Arc::new(Reel::default());
        let (say, wishes) = mpsc::channel();
        let (its, from) = (reel.clone(), path.clone());
        // A film that cannot be read leaves the still picture.
        std::thread::spawn(move || its.play(number, &from, wishes, &jobs));
        Self {
            number,
            path,
            say,
            said: "stop".into(),
            reel,
        }
    }

    pub(super) fn ask(&mut self, wish: String) {
        if wish != self.said {
            let _ = self.say.send(wish.clone());
            self.said = wish;
        }
    }
}

impl Drop for Film {
    fn drop(&mut self) {
        // Not started yet: it ends by itself, as nobody can ask it any more.
        self.reel.kill();
    }
}

impl Reel {
    fn kill(&self) {
        if let Some(mut child) = self.child.lock().ok().and_then(|mut c| c.take()) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn play(
        &self,
        number: u64,
        path: &Path,
        wishes: mpsc::Receiver<String>,
        jobs: &mpsc::Sender<Message>,
    ) -> Option<()> {
        let first = wishes.recv().ok()?;
        let mut child = program(&["film", &path.to_string_lossy()])
            .ok()?
            .stdin(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let (mut out, mut asks) = (child.stdout.take()?, child.stdin.take()?);
        *self.child.lock().ok()? = Some(child);
        std::thread::spawn(move || {
            for wish in std::iter::once(first).chain(wishes) {
                if writeln!(asks, "{wish}").is_err() {
                    break;
                }
            }
        });
        let size = preview::receive_size(&mut out);
        while let Some(size) = size
            && let Some((time, points)) = preview::receive_picture(&mut out, size)
        {
            let points = Arc::new(points);
            *self.seen.lock().ok()? = Some(points.clone());
            if jobs.send(Message::Picture(number, time, points)).is_err() {
                break;
            }
        }
        self.kill();
        None
    }
}

/// Small pictures for the timeline: of the whole video, one after the other, or of a part
/// of it, all at once. Ends as soon as newer ones are wanted.
pub(super) fn strip(
    number: u64,
    latest: &AtomicU64,
    path: &Path,
    part: Option<(f64, f64)>,
) -> Option<()> {
    let wanted = || latest.load(Relaxed) == number;
    let (path, count) = (path.to_string_lossy(), THUMBS.to_string());
    let mut args = vec!["strip", &path, &count];
    let numbers = part.map(|(from, long)| [from.to_string(), long.to_string()]);
    if let Some(numbers) = &numbers {
        // The wheel often turns on.
        std::thread::sleep(Duration::from_millis(200));
        args.extend(numbers.iter().map(String::as_str));
    }
    if !wanted() {
        return None;
    }
    let mut child = program(&args).ok()?.stderr(Stdio::null()).spawn().ok()?;
    let mut out = child.stdout.take()?;
    let size = preview::receive_size(&mut out);
    let (mut at, mut all) = (0, Vec::new());
    while wanted()
        && let Some(size) = size
        && let Some((_, points)) = preview::receive_picture(&mut out, size)
    {
        let whole = Crop {
            x: 0.0,
            y: 0.0,
            w: 1.0,
            h: 1.0,
        };
        let rgb = points.original(whole, size);
        if part.is_some() {
            all.push(rgb);
            continue;
        }
        later(move |app| {
            if app.strips.load(Relaxed) == number && at < THUMBS {
                app.thumbs.set_row_data(at, image(&rgb, size));
            }
        });
        at += 1;
    }
    if let (Some(part), Some(size)) = (part, size)
        && all.len() == THUMBS
    {
        later(move |app| {
            if app.strips.load(Relaxed) == number
                && let Some(ui) = app.ui.upgrade()
            {
                let all: Vec<_> = all.iter().map(|rgb| image(rgb, size)).collect();
                app.thumbs.set_vec(all);
                ui.set_thumbs_from(part.0 as f32);
                ui.set_thumbs_long(part.1 as f32);
            }
        });
    }
    let _ = child.kill();
    let _ = child.wait();
    None
}

/// Paints the newest state and the newest picture of the film, and skips what is
/// already out of date.
pub(super) fn painter(inbox: mpsc::Receiver<Message>, ui: slint::Weak<Main>) {
    let mut jobs: Vec<Option<(Job, Brush)>> = Vec::new();
    let mut film: Option<(u64, f64, Arc<Points>)> = None;
    // The original changes only with the picture, the part and the size.
    let mut last: Option<(Arc<Points>, Crop, (usize, usize))> = None;
    while let Ok(first) = inbox.recv() {
        let (mut new, mut moved) = (None, None);
        for message in std::iter::once(first).chain(inbox.try_iter()) {
            match message {
                Message::Jobs(j) => new = Some(j),
                Message::Picture(number, time, points) => {
                    film = Some((number, time, points));
                    moved = Some(time);
                }
            }
        }
        let all = new.is_some();
        if let Some(new) = new {
            let mut old = std::mem::take(&mut jobs).into_iter();
            jobs = new
                .into_iter()
                .map(|job| {
                    let old = old.next().flatten().map(|(_, brush)| brush);
                    let j = job?;
                    let brush = Brush::new(&j.source, &j.wall, j.screen, j.dim, j.size, old);
                    Some((j, brush.ok()?))
                })
                .collect();
        }
        let (mut original, mut done) = (None, Vec::new());
        for (i, job) in jobs.iter_mut().enumerate() {
            let Some((job, brush)) = job else { continue };
            let points = match &film {
                Some((number, _, points)) if job.film == Some(*number) => points,
                _ if !all => continue,
                _ => job.source.first(),
            };
            if let Some(small) = job.small {
                let seen = job.wall.visible(job.screen);
                if !last
                    .as_ref()
                    .is_some_and(|(p, c, n)| Arc::ptr_eq(p, points) && *c == seen && *n == small)
                {
                    original = Some((points.original(seen, small), small));
                    last = Some((points.clone(), seen, small));
                }
            }
            done.push((i, brush.draw(points), job.size, job.small.is_none()));
        }
        // All at once, so that the window is painted once.
        let _ = ui.upgrade_in_event_loop(move |ui| {
            if let Some(time) = moved
                && !ui.get_held()
            {
                ui.set_at(time as f32);
            }
            if let Some((original, small)) = original {
                ui.set_original(image(&original, small));
            }
            for (i, rgb, size, board) in done {
                let picture = image(&rgb, size);
                if !board {
                    ui.set_picture(picture);
                } else if let Some(row) = ui.get_boards().row_data(i) {
                    ui.get_boards().set_row_data(i, Board { picture, ..row });
                }
            }
        });
    }
}

pub(super) fn image(rgb: &[u8], (w, h): (usize, usize)) -> slint::Image {
    let mut pixels = SharedPixelBuffer::<slint::Rgb8Pixel>::new(w as u32, h as u32);
    pixels.make_mut_bytes().copy_from_slice(rgb);
    slint::Image::from_rgb8(pixels)
}
