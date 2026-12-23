//! Opens the window: with OpenGL, or with Direct3D 12 where OpenGL is too old.
//!
//! Some Windows sessions only offer the OpenGL 1.1 that is part of Windows: Remote Desktop
//! with many graphics drivers, virtual machines, and PCs without their graphics driver.
//! MirrorPilot needs OpenGL 2.0, so it used to close there without a word. Direct3D 12 is
//! part of Windows 10 and 11, with a software renderer for when no graphics card can be used.
//!
//! OpenGL stays the first choice: it is what MirrorPilot has always used and measured, and
//! nothing of Direct3D is loaded while it works.

use adb_mirror::{applog, brand};
use eframe::egui_wgpu::{SurfaceErrorAction, WgpuConfiguration, WgpuSetupCreateNew};
use eframe::{egui, wgpu, Renderer};
use std::cell::Cell;
use std::sync::Arc;

/// Opens the window and runs the app until it is closed. When no window can be opened, says
/// why in a message box: a program without a console has no other place to say it.
pub(super) fn open_window(
    app_name: &str,
    viewport: egui::ViewportBuilder,
    create_app: fn(&eframe::CreationContext<'_>) -> Box<dyn eframe::App>,
) -> eframe::Result<()> {
    let app_created = Cell::new(false);
    let open = |renderer: Renderer| {
        let options = eframe::NativeOptions {
            viewport: viewport.clone(),
            renderer,
            wgpu_options: direct3d_options(),
            ..Default::default()
        };
        eframe::run_native(
            app_name,
            options,
            Box::new(|cc| {
                app_created.set(true);
                if let Some(state) = &cc.wgpu_render_state {
                    applog::info(&format!(
                        "Drawing the window with Direct3D 12 on {}",
                        state.adapter.get_info().name
                    ));
                }
                Ok(create_app(cc))
            }),
        )
    };

    let Err(opengl) = open(Renderer::Glow) else {
        return Ok(());
    };
    // The app runs once: an error after it was created isn't about opening the window.
    if app_created.get() {
        applog::error(&format!("The window closed: {opengl}"));
        show_error(&closed_message(&opengl.to_string()));
        return Err(opengl);
    }
    applog::info(&format!("OpenGL can't draw the window here: {opengl}"));

    let Err(direct3d) = open(Renderer::Wgpu) else {
        return Ok(());
    };
    applog::error(&format!("Direct3D 12 can't draw the window: {direct3d}"));
    show_error(&if app_created.get() {
        closed_message(&direct3d.to_string())
    } else {
        cannot_open_message(&opengl.to_string(), &direct3d.to_string())
    });
    Err(direct3d)
}

fn direct3d_options() -> WgpuConfiguration {
    let mut setup = WgpuSetupCreateNew {
        power_preference: wgpu::PowerPreference::LowPower,
        device_descriptor: Arc::new(|_| wgpu::DeviceDescriptor {
            label: Some("MirrorPilot window"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default(),
            // The default sets aside 256 + 64 MB at once, for games.
            memory_hints: wgpu::MemoryHints::MemoryUsage,
        }),
        ..Default::default()
    };
    // wgpu can also use OpenGL and Vulkan, but those come from the graphics driver.
    setup.instance_descriptor.backends = wgpu::Backends::DX12;
    WgpuConfiguration {
        wgpu_setup: setup.into(),
        on_surface_error: Arc::new(|error| match error {
            // The surface is gone and only a new one can show anything again.
            wgpu::SurfaceError::Lost => SurfaceErrorAction::RecreateSurface,
            // A minimized window reports `Outdated` on every frame.
            _ => SurfaceErrorAction::SkipFrame,
        }),
        ..Default::default()
    }
}

fn cannot_open_message(opengl: &str, direct3d: &str) -> String {
    format!(
        "MirrorPilot can't open its window, because neither OpenGL 2.0 nor Direct3D 12 works \
         here.\n\n\
         Install the graphics driver from your PC's or graphics card's maker, restart Windows \
         and try again. The mirrorpilot command works without a window.\n\n\
         OpenGL: {}\nDirect3D 12: {}",
        opengl.trim(),
        direct3d.trim()
    )
}

fn closed_message(error: &str) -> String {
    format!(
        "MirrorPilot's window closed because of an error. Start MirrorPilot again to go on.\n\n{}",
        error.trim()
    )
}

#[cfg(windows)]
fn show_error(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_OK, MB_SETFOREGROUND,
    };
    let wide = |s: &str| -> Vec<u16> { s.encode_utf16().chain(std::iter::once(0)).collect() };
    let (text, title) = (wide(text), wide(brand::PRODUCT_NAME));
    // SAFETY: both strings end with a null and outlive the call; no owner window is needed.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

#[cfg(not(windows))]
fn show_error(text: &str) {
    eprintln!("{}: {text}", brand::PRODUCT_NAME);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_message_gives_both_reasons_and_what_to_do() {
        let text = cannot_open_message("egui_glow requires opengl 2.0+. ", "no adapter");
        assert!(text.contains("Install the graphics driver"));
        assert!(text.contains("OpenGL: egui_glow requires opengl 2.0+.\n"));
        assert!(text.ends_with("Direct3D 12: no adapter"));
    }

    #[test]
    fn the_fallback_only_uses_direct3d_12() {
        let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = direct3d_options().wgpu_setup else {
            panic!("expected a new wgpu setup");
        };
        assert_eq!(setup.instance_descriptor.backends, wgpu::Backends::DX12);
    }

    #[test]
    fn a_lost_surface_is_made_again_and_a_minimized_window_waits() {
        let on_error = direct3d_options().on_surface_error;
        assert!(matches!(
            on_error(wgpu::SurfaceError::Lost),
            SurfaceErrorAction::RecreateSurface
        ));
        assert!(matches!(
            on_error(wgpu::SurfaceError::Outdated),
            SurfaceErrorAction::SkipFrame
        ));
    }
}
