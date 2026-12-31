use std::{env, fs, path::Path, slice};
use windows::Win32::Graphics::Direct3D::Fxc::D3DCompile;
use windows::core::PCSTR;

fn compile(source: &[u8], entry: &str, target: &str) -> Vec<u8> {
    let (entry, target) = (format!("{entry}\0"), format!("{target}\0"));
    let (mut code, mut errors) = (None, None);
    unsafe {
        let result = D3DCompile(
            source.as_ptr().cast(),
            source.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry.as_ptr()),
            PCSTR(target.as_ptr()),
            1 << 15, // D3DCOMPILE_OPTIMIZATION_LEVEL3
            0,
            &mut code,
            Some(&mut errors),
        );
        if let Err(e) = result {
            let text = errors.map(|b| {
                let bytes =
                    slice::from_raw_parts(b.GetBufferPointer().cast::<u8>(), b.GetBufferSize());
                String::from_utf8_lossy(bytes).into_owned()
            });
            panic!("shader {entry}: {e} {}", text.unwrap_or_default());
        }
        let code = code.expect("no shader code");
        slice::from_raw_parts(code.GetBufferPointer().cast::<u8>(), code.GetBufferSize()).to_vec()
    }
}

fn main() {
    let config = slint_build::CompilerConfiguration::new().with_style("fluent-dark".into());
    slint_build::compile_with_config("ui/window.slint", config).expect("ui/window.slint");
    // Libraries of Windows from its own folder only (LOAD_LIBRARY_SEARCH_SYSTEM32).
    println!("cargo:rustc-link-arg-bins=/DEPENDENTLOADFLAG:0x800");
    // Loaded only by the process that asks for updates.
    println!("cargo:rustc-link-arg-bins=/DELAYLOAD:winhttp.dll");
    println!("cargo:rustc-link-arg-bins=delayimp.lib");
    println!("cargo:rerun-if-changed=ui/icon.ico");
    winresource::WindowsResource::new()
        .set_icon("ui/icon.ico")
        .set("ProductName", "Lettermural")
        .set("LegalCopyright", "GPL-3.0-only")
        .compile()
        .expect("icon");
    println!("cargo:rerun-if-changed=src/grid.hlsl");
    let source = fs::read("src/grid.hlsl").expect("src/grid.hlsl");
    let out = env::var("OUT_DIR").unwrap();
    fs::write(
        Path::new(&out).join("vs.cso"),
        compile(&source, "vs", "vs_4_0"),
    )
    .unwrap();
    fs::write(
        Path::new(&out).join("ps.cso"),
        compile(&source, "ps", "ps_4_0"),
    )
    .unwrap();
}
