//! One window per screen; the graphics card turns the grid into letters.

use crate::desktop::{Host, Screen};
use crate::scene::{Cell, changed};
use std::ffi::c_void;
use windows::Win32::Foundation::{HMODULE, HWND, POINT, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_11_0,
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::{
    DCompositionCreateDevice, IDCompositionDevice, IDCompositionTarget, IDCompositionVisual,
};
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, Interface, Result, w};

pub struct Gpu {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    composition: IDCompositionDevice,
    factory: IDXGIFactory2,
    cell: (usize, usize),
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

/// Characters 32 to 126 side by side, one byte per pixel.
fn atlas((cw, ch): (usize, usize)) -> Result<Vec<u8>> {
    let (width, height) = (cw * 95, ch);
    unsafe {
        let dc = CreateCompatibleDC(None);
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
        let font = CreateFontW(
            ch as i32,
            cw as i32,
            0,
            0,
            FW_BOLD.0 as i32,
            0,
            0,
            0,
            DEFAULT_CHARSET,
            OUT_DEFAULT_PRECIS,
            CLIP_DEFAULT_PRECIS,
            ANTIALIASED_QUALITY,
            FIXED_PITCH.0 as u32,
            w!("Consolas"),
        );
        let (old_bitmap, old_font) = (
            SelectObject(dc, bitmap.into()),
            SelectObject(dc, font.into()),
        );
        SetBkMode(dc, TRANSPARENT);
        SetTextColor(dc, windows::Win32::Foundation::COLORREF(0x00FF_FFFF));
        for i in 0..95u16 {
            let _ = TextOutW(dc, i32::from(i) * cw as i32, 0, &[i + 32]);
        }
        let _ = GdiFlush();
        let pixels = std::slice::from_raw_parts(bits.cast::<[u8; 4]>(), width * height);
        let ink = pixels.iter().map(|p| p[1]).collect();
        SelectObject(dc, old_bitmap);
        SelectObject(dc, old_font);
        let _ = DeleteObject(bitmap.into());
        let _ = DeleteObject(font.into());
        let _ = DeleteDC(dc);
        Ok(ink)
    }
}

impl Gpu {
    pub fn new(cell: (usize, usize), palette: &[[u8; 4]; 256]) -> Result<Self> {
        let (mut device, mut context) = (None, None);
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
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
            let factory: IDXGIFactory2 = dxgi.GetAdapter()?.GetParent()?;
            let composition: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;

            let (mut vs, mut ps, mut raster, mut size) = (None, None, None, None);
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
            device.CreateBuffer(&size_desc, Some(&size_start), Some(&mut size))?;
            let letters = texture(
                &device,
                (cell.0 * 95, cell.1),
                DXGI_FORMAT_R8_UNORM,
                Some(&atlas(cell)?),
            )?;
            let colors = texture(&device, (256, 1), DXGI_FORMAT_B8G8R8A8_UNORM, Some(palette))?;

            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            context.VSSetShader(vs.as_ref(), None);
            context.PSSetShader(ps.as_ref(), None);
            context.RSSetState(raster.as_ref());
            context.PSSetConstantBuffers(0, Some(&[size]));
            context.PSSetShaderResources(1, Some(&[Some(letters.1), Some(colors.1)]));
            Ok(Self {
                device,
                context,
                composition,
                factory,
                cell,
            })
        }
    }

    pub fn commit(&self) -> Result<()> {
        unsafe { self.composition.Commit() }
    }
}

pub struct Pane {
    pub window: HWND,
    pub cols: usize,
    pub rows: usize,
    pixels: (usize, usize),
    chain: IDXGISwapChain1,
    target: ID3D11RenderTargetView,
    cells: ID3D11Texture2D,
    cells_view: ID3D11ShaderResourceView,
    shown: Vec<Cell>,
    // Must live as long as the window shows something.
    _composition: (IDCompositionTarget, IDCompositionVisual),
}

impl Pane {
    pub fn new(
        gpu: &Gpu,
        host: Host,
        screen: &Screen,
        class: windows::core::PCWSTR,
    ) -> Result<Self> {
        let a = screen.area;
        let (width, height) = ((a.right - a.left) as usize, (a.bottom - a.top) as usize);
        let (cols, rows) = (width.div_ceil(gpu.cell.0), height.div_ceil(gpu.cell.1));
        unsafe {
            let window = CreateWindowExW(
                WS_EX_NOREDIRECTIONBITMAP
                    | WS_EX_NOACTIVATE
                    | WS_EX_NOPARENTNOTIFY
                    | WS_EX_TRANSPARENT,
                class,
                w!("Letterpane"),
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
                width as i32,
                height as i32,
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
            root.SetRoot(&visual)?;
            Ok(Self {
                window,
                cols,
                rows,
                pixels: (width, height),
                chain,
                target: target.ok_or_else(Error::empty)?,
                cells,
                cells_view,
                shown: Vec::new(),
                _composition: (root, visual),
            })
        }
    }

    /// Shows a frame. Returns false if it equals the last one and nothing was drawn.
    pub fn show(&mut self, gpu: &Gpu, frame: &[Cell], partial: bool) -> Result<bool> {
        assert_eq!(frame.len(), self.cols * self.rows);
        let everything = [0, 0, self.cols, self.rows];
        let first = self.shown.is_empty();
        let part = if first {
            everything
        } else {
            match changed(&self.shown, frame, self.cols) {
                None => return Ok(false),
                Some(part) if partial => part,
                Some(_) => everything,
            }
        };
        let (cw, ch) = gpu.cell;
        let rect = RECT {
            left: (part[0] * cw) as i32,
            top: (part[1] * ch) as i32,
            right: (part[2] * cw).min(self.pixels.0) as i32,
            bottom: (part[3] * ch).min(self.pixels.1) as i32,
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
            c.PSSetShaderResources(0, Some(&[Some(self.cells_view.clone())]));
            c.RSSetViewports(Some(&[D3D11_VIEWPORT {
                Width: self.pixels.0 as f32,
                Height: self.pixels.1 as f32,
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
