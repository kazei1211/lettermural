//! One window per screen; the graphics card turns the grid into letters.

use crate::desktop::{Host, Screen};
use crate::pack::{Cell, Info, Palette};
use windows::Win32::Foundation::{HMODULE, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_0,
    D3D_FEATURE_LEVEL_11_0, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::{
    DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR, DCompositionCreateDevice, IDCompositionDevice,
    IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::MapWindowPoints;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, Interface, PCWSTR, Result, w};
use windows_numerics::Matrix3x2;

pub struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    composition: IDCompositionDevice,
    factory: IDXGIFactory2,
    /// No usable graphics card: the processor draws, so only still pictures.
    pub software: bool,
}

fn texture<T>(
    device: &ID3D11Device,
    (width, height): (usize, usize),
    format: DXGI_FORMAT,
    data: Option<&[T]>,
) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width as u32,
        Height: height as u32,
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: if data.is_some() {
            D3D11_USAGE_IMMUTABLE
        } else {
            D3D11_USAGE_DYNAMIC
        },
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: if data.is_some() {
            0
        } else {
            D3D11_CPU_ACCESS_WRITE.0 as u32
        },
        MiscFlags: 0,
    };
    let start = data.map(|d| {
        assert_eq!(d.len(), width * height);
        D3D11_SUBRESOURCE_DATA {
            pSysMem: d.as_ptr().cast(),
            SysMemPitch: (width * size_of::<T>()) as u32,
            SysMemSlicePitch: 0,
        }
    });
    let (mut texture, mut view) = (None, None);
    unsafe {
        device.CreateTexture2D(
            &desc,
            start.as_ref().map(|s| s as *const _),
            Some(&mut texture),
        )?;
        let texture = texture.ok_or_else(Error::empty)?;
        device.CreateShaderResourceView(&texture, None, Some(&mut view))?;
        Ok((texture, view.ok_or_else(Error::empty)?))
    }
}

impl Gpu {
    pub fn new() -> Result<Self> {
        Self::with(D3D_DRIVER_TYPE_HARDWARE).or_else(|_| Self::with(D3D_DRIVER_TYPE_WARP))
    }

    fn with(kind: D3D_DRIVER_TYPE) -> Result<Self> {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                kind,
                HMODULE::default(),
                // Without the second flag the driver starts a thread per CPU core.
                D3D11_CREATE_DEVICE_SINGLETHREADED
                    | D3D11_CREATE_DEVICE_PREVENT_INTERNAL_THREADING_OPTIMIZATIONS
                    | D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_0]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                Some(&mut context),
            )?;
            let device = device.ok_or_else(Error::empty)?;
            let context: ID3D11DeviceContext = context.ok_or_else(Error::empty)?;
            let dxgi: IDXGIDevice = device.cast()?;
            let adapter: IDXGIAdapter1 = dxgi.GetAdapter()?.cast()?;
            let software = adapter.GetDesc1()?.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0;
            let factory: IDXGIFactory2 = adapter.GetParent()?;
            let composition: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;

            let (mut vs, mut ps, mut raster) = (None, None, None);
            let vs_code = include_bytes!(concat!(env!("OUT_DIR"), "/vs.cso"));
            let ps_code = include_bytes!(concat!(env!("OUT_DIR"), "/ps.cso"));
            device.CreateVertexShader(vs_code, None, Some(&mut vs))?;
            device.CreatePixelShader(ps_code, None, Some(&mut ps))?;
            let raster_desc = D3D11_RASTERIZER_DESC {
                FillMode: D3D11_FILL_SOLID,
                CullMode: D3D11_CULL_NONE,
                ScissorEnable: true.into(),
                ..Default::default()
            };
            device.CreateRasterizerState(&raster_desc, Some(&mut raster))?;
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(vs.as_ref(), None);
            context.PSSetShader(ps.as_ref(), None);
            context.RSSetState(raster.as_ref());
            Ok(Self {
                device,
                context,
                composition,
                factory,
                software,
            })
        }
    }

    pub fn commit(&self) -> Result<()> {
        unsafe { self.composition.Commit() }
    }
}

/// Where a wallpaper of `file` pixels goes on a screen: scale, left, top. The
/// grid may stick out by part of a cell; any other size is scaled to fill.
fn placed(file: (usize, usize), cell: (usize, usize), screen: (usize, usize)) -> (f32, f32, f32) {
    let fits = |f: usize, c: usize, s: usize| (s..s + c).contains(&f);
    if fits(file.0, cell.0, screen.0) && fits(file.1, cell.1, screen.1) {
        return (1.0, 0.0, 0.0);
    }
    let of = |f: usize, s: usize| s as f32 / f as f32;
    let scale = of(file.0, screen.0).max(of(file.1, screen.1));
    let side = |f: usize, s: usize| (s as f32 - f as f32 * scale) / 2.0;
    (scale, side(file.0, screen.0), side(file.1, screen.1))
}

/// Smallest box (left, top, right, bottom, in cells) around all differences.
fn changed(old: &[Cell], new: &[Cell], cols: usize) -> Option<[usize; 4]> {
    let mut found: Option<[usize; 4]> = None;
    for (row, (a, b)) in old.chunks(cols).zip(new.chunks(cols)).enumerate() {
        let Some(first) = a.iter().zip(b).position(|(a, b)| a != b) else {
            continue;
        };
        let last = a.iter().zip(b).rposition(|(a, b)| a != b).unwrap_or(first);
        let r = found.get_or_insert([first, row, last + 1, row + 1]);
        *r = [r[0].min(first), r[1], r[2].max(last + 1), row + 1];
    }
    found
}

pub struct Pane {
    window: HWND,
    cell: (usize, usize),
    cols: usize,
    rows: usize,
    size: ID3D11Buffer,
    chain: IDXGISwapChain1,
    target: ID3D11RenderTargetView,
    cells: ID3D11Texture2D,
    /// Cells, letters, colors, in the order of the shader.
    views: [Option<ID3D11ShaderResourceView>; 3],
    shown: Vec<Cell>,
    // Must live as long as the window shows something.
    _composition: (IDCompositionTarget, IDCompositionVisual),
}

impl Pane {
    pub fn new(
        gpu: &Gpu,
        host: Host,
        screen: &Screen,
        info: &Info,
        palette: &Palette,
        class: PCWSTR,
    ) -> Result<Self> {
        let a = screen.area;
        let visible = ((a.right - a.left) as usize, (a.bottom - a.top) as usize);
        let (cell, cols, rows) = (info.cell, info.cols, info.rows);
        let (width, height) = (cols * cell.0, rows * cell.1);
        let mut size = None;
        unsafe {
            let size_data = [cell.0 as u32, cell.1 as u32, 0, 0];
            let size_desc = D3D11_BUFFER_DESC {
                ByteWidth: 16,
                Usage: D3D11_USAGE_IMMUTABLE,
                BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                ..Default::default()
            };
            let size_start = D3D11_SUBRESOURCE_DATA {
                pSysMem: size_data.as_ptr().cast(),
                ..Default::default()
            };
            gpu.device
                .CreateBuffer(&size_desc, Some(&size_start), Some(&mut size))?;
            let ink = info.set.ink(cell)?;
            let sheet = (cell.0 * info.set.count(), cell.1);
            let letters = texture(&gpu.device, sheet, DXGI_FORMAT_R8_UNORM, Some(&ink))?;
            let format = DXGI_FORMAT_B8G8R8A8_UNORM;
            let colors = texture(&gpu.device, (256, 1), format, Some(palette))?;
            let window = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_NOACTIVATE
                    | WS_EX_NOPARENTNOTIFY
                    | WS_EX_TRANSPARENT,
                class,
                w!("Lettermural"),
                WS_CHILD | WS_CLIPSIBLINGS,
                0,
                0,
                0,
                0,
                Some(host.parent),
                None,
                None,
                None,
            )?;
            let mut corner = [POINT {
                x: a.left,
                y: a.top,
            }];
            MapWindowPoints(None, Some(host.parent), &mut corner);
            SetWindowPos(
                window,
                Some(host.icons.unwrap_or(HWND_TOP)),
                corner[0].x,
                corner[0].y,
                visible.0 as i32,
                visible.1 as i32,
                SWP_NOACTIVATE | SWP_SHOWWINDOW,
            )?;
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: width as u32,
                Height: height as u32,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                Scaling: DXGI_SCALING_STRETCH, // required for composition
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                ..Default::default()
            };
            let chain = gpu
                .factory
                .CreateSwapChainForComposition(&gpu.device, &desc, None)?;
            let buffer: ID3D11Texture2D = chain.GetBuffer(0)?;
            let mut target = None;
            gpu.device
                .CreateRenderTargetView(&buffer, None, Some(&mut target))?;
            let (cells, cells_view) =
                texture::<Cell>(&gpu.device, (cols, rows), DXGI_FORMAT_R8G8_UINT, None)?;
            let root = gpu.composition.CreateTargetForHwnd(window, true)?;
            let visual = gpu.composition.CreateVisual()?;
            visual.SetContent(&chain)?;
            let (scale, left, top) = placed((width, height), cell, visible);
            if scale != 1.0 {
                visual.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
                visual.SetTransform2(&Matrix3x2 {
                    m11: scale,
                    m22: scale,
                    m31: left,
                    m32: top,
                    ..Default::default()
                })?;
            }
            root.SetRoot(&visual)?;
            Ok(Self {
                window,
                cell,
                cols,
                rows,
                size: size.ok_or_else(Error::empty)?,
                chain,
                target: target.ok_or_else(Error::empty)?,
                cells,
                views: [Some(cells_view), Some(letters.1), Some(colors.1)],
                shown: Vec::new(),
                _composition: (root, visual),
            })
        }
    }

    /// False after Explorer has ended or when the screen is no longer there.
    pub fn fits(&self, screen: &Screen) -> bool {
        let mut area = RECT::default();
        unsafe { GetWindowRect(self.window, &mut area).is_ok() && area == screen.area }
    }

    /// Back to the place directly below the icons.
    pub fn raise(&self, host: Host) {
        let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
        let above = Some(host.icons.unwrap_or(HWND_TOP));
        unsafe {
            let _ = SetWindowPos(self.window, above, 0, 0, 0, 0, flags);
        }
    }

    /// Shows a frame. Returns false if it equals the last one and nothing was drawn.
    pub fn show(&mut self, gpu: &Gpu, frame: &[Cell]) -> Result<bool> {
        assert_eq!(frame.len(), self.cols * self.rows);
        let everything = [0, 0, self.cols, self.rows];
        let first = self.shown.is_empty();
        let part = if first {
            everything
        } else {
            match changed(&self.shown, frame, self.cols) {
                None => return Ok(false),
                Some(part) => part,
            }
        };
        let (cw, ch) = self.cell;
        let rect = RECT {
            left: (part[0] * cw) as i32,
            top: (part[1] * ch) as i32,
            right: (part[2] * cw) as i32,
            bottom: (part[3] * ch) as i32,
        };
        unsafe {
            let c = &gpu.context;
            let mut map = D3D11_MAPPED_SUBRESOURCE::default();
            c.Map(&self.cells, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut map))?;
            for (row, line) in frame.chunks(self.cols).enumerate() {
                let to = map
                    .pData
                    .cast::<u8>()
                    .add(row * map.RowPitch as usize)
                    .cast::<Cell>();
                std::ptr::copy_nonoverlapping(line.as_ptr(), to, line.len());
            }
            c.Unmap(&self.cells, 0);
            c.OMSetRenderTargets(Some(&[Some(self.target.clone())]), None);
            c.PSSetConstantBuffers(0, Some(&[Some(self.size.clone())]));
            c.PSSetShaderResources(0, Some(&self.views));
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: (self.cols * cw) as f32,
                Height: (self.rows * ch) as f32,
                MaxDepth: 1.0,
                ..Default::default()
            }]));
            c.RSSetScissorRects(Some(&[rect]));
            c.Draw(3, 0);
            let mut dirty = [rect];
            let whole = part == everything;
            let parameters = DXGI_PRESENT_PARAMETERS {
                DirtyRectsCount: if whole { 0 } else { 1 },
                pDirtyRects: if whole {
                    std::ptr::null_mut()
                } else {
                    dirty.as_mut_ptr()
                },
                ..Default::default()
            };
            self.chain.Present1(0, DXGI_PRESENT(0), &parameters).ok()?;
        }
        self.shown.clear();
        self.shown.extend_from_slice(frame);
        Ok(true)
    }
}

impl Drop for Pane {
    fn drop(&mut self) {
        // Fails if Explorer already took it away.
        unsafe {
            let _ = DestroyWindow(self.window);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_box_is_tight() {
        let old = vec![[0, 0]; 10 * 5];
        let mut new = old.clone();
        assert_eq!(changed(&old, &new, 10), None);
        new[2 * 10 + 7] = [1, 0];
        new[3 * 10 + 4] = [0, 1];
        assert_eq!(changed(&old, &new, 10), Some([4, 2, 8, 4]));
    }

    #[test]
    fn fills_the_screen_without_gaps() {
        // 1080 rows are 67.5 cells: the grid is a little larger, not scaled.
        assert_eq!(placed((1920, 1088), (8, 16), (1920, 1080)), (1.0, 0.0, 0.0));
        assert_eq!(placed((1920, 1080), (8, 12), (3840, 2160)), (2.0, 0.0, 0.0));
        for screen in [(1080, 2560), (2560, 1440), (3440, 1440), (640, 480)] {
            let (scale, left, top) = placed((2560, 1440), (8, 16), screen);
            assert!(left <= 0.01 && top <= 0.01, "{screen:?}");
            assert!(
                left + 2560.0 * scale >= screen.0 as f32 - 0.01,
                "{screen:?}"
            );
            assert!(top + 1440.0 * scale >= screen.1 as f32 - 0.01, "{screen:?}");
        }
    }
}
