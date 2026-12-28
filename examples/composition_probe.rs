use windows::Win32::Foundation::{HMODULE, POINT, RECT};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::DirectComposition::{DCompositionCreateDevice, IDCompositionDevice};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM,
};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGISurface};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, Interface, Result, w};

fn main() -> Result<()> {
    let driver = match std::env::args().nth(1).as_deref() {
        None => D3D_DRIVER_TYPE_HARDWARE,
        Some("--warp") => D3D_DRIVER_TYPE_WARP,
        Some(_) => {
            return Err(Error::new(
                windows::core::HRESULT(0x80070057u32 as i32),
                "Use --warp to select the software adapter.",
            ));
        }
    };
    let adapter = probe(driver)?;
    println!("DirectComposition committed a premultiplied BGRA surface on {adapter}.");
    Ok(())
}

fn probe(driver: D3D_DRIVER_TYPE) -> Result<String> {
    // All COM interfaces stay on this thread. The temporary HWND remains live through the commit.
    unsafe {
        let mut device = None;
        let mut context = None;
        D3D11CreateDevice(
            None,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )?;
        let device = device.ok_or_else(Error::from_win32)?;
        let context: ID3D11DeviceContext1 = context.ok_or_else(Error::from_win32)?.cast()?;
        let dxgi: IDXGIDevice = device.cast()?;
        let desc = dxgi.GetAdapter()?.GetDesc()?;
        let adapter = String::from_utf16_lossy(&desc.Description)
            .trim_end_matches('\0')
            .to_owned();
        let composition: IDCompositionDevice = DCompositionCreateDevice(&dxgi)?;
        let surface = composition.CreateSurface(
            64,
            64,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            DXGI_ALPHA_MODE_PREMULTIPLIED,
        )?;
        let mut offset = POINT::default();
        let dxgi_surface: IDXGISurface = surface.BeginDraw(None, &mut offset)?;
        let texture: ID3D11Texture2D = dxgi_surface.cast()?;
        let mut view = None;
        device.CreateRenderTargetView(&texture, None, Some(&mut view))?;
        let view = view.ok_or_else(Error::from_win32)?;
        let rect = RECT {
            left: offset.x,
            top: offset.y,
            right: offset.x + 64,
            bottom: offset.y + 64,
        };
        context.ClearView(&view, &[0.10, 0.31, 0.35, 0.5], Some(&[rect]));
        surface.EndDraw()?;

        let hwnd = CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP,
            w!("Static"),
            w!("GlassDrift composition probe"),
            WS_POPUP,
            0,
            0,
            64,
            64,
            None,
            None,
            None,
            None,
        )?;
        let result = (|| {
            let target = composition.CreateTargetForHwnd(hwnd, true)?;
            let visual = composition.CreateVisual()?;
            visual.SetContent(&surface)?;
            target.SetRoot(&visual)?;
            composition.Commit()?;
            composition.WaitForCommitCompletion()?;
            Ok(adapter)
        })();
        let _ = DestroyWindow(hwnd);
        result
    }
}
