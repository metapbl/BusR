//! 서울시내버스 노선 운행기록 수집 프로그램 (Rust판) 실행 파일.

// release는 Windows 창 프로그램: 콘솔 창을 같이 띄우지 않는다. debug는 오류 메시지를 보려고 콘솔을 둔다
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod dialogs;
mod images;
mod keys;
mod log;
mod map;
mod search;
mod theme;

use std::path::PathBuf;
use std::time::Instant;

use busr_core::config::Config;

fn main() -> eframe::Result {
    // 진단: 환경 변수 BUSR_DIAG가 있으면 실행부터의 시간과 느린 화면을 로그에 남긴다 (DBR D054)
    let diag = std::env::var_os("BUSR_DIAG").map(|_| app::Diag::new(Instant::now()));
    let title = format!(
        "서울시내버스 노선 운행기록 수집 프로그램 v{}",
        env!("CARGO_PKG_VERSION")
    );
    let dir = program_dir();
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title(&title)
        .with_inner_size([1350.0, 1000.0])
        .with_min_inner_size(app::MIN_WINDOW);
    // 넣어 둔 그림이라 실패하지 않는다 (images 시험이 확인)
    if let Ok(icon) = eframe::icon_data::from_png_bytes(images::WINDOW_ICON) {
        viewport = viewport.with_icon(icon);
    }
    let mut options = eframe::NativeOptions {
        // VMware 시험용: Metal이 없어 OpenGL로 그린다 (DBR D121)
        renderer: eframe::Renderer::Glow,
        viewport,
        // 창 위치·크기: eframe이 모니터 목록에 맞춰 복원한다 (화면 밖이면 안으로, DBR D061 수정)
        persist_window: true,
        persistence_path: Some(dir.join("Seoul_Bus_Window.ron")),
        ..Default::default()
    };
    graphics(&mut options.wgpu_options);
    // 창을 띄우기 전에 읽는다 (화면 스레드가 돌기 시작한 뒤에는 파일을 읽지 않는다)
    let config_path = dir.join("Seoul_Bus_Config.ini");
    let config = Config::load(&config_path);
    let fonts = app::load_fonts();
    eframe::run_native(
        &title,
        options,
        Box::new(move |cc| {
            Ok(Box::new(app::App::new(
                cc,
                dir,
                config_path,
                config,
                fonts,
                diag,
            )))
        }),
    )
}

/// 그래픽: Windows는 DirectX 12·OpenGL만 연다. Intel UHD 600 드라이버가 Vulkan을 여는 순간 접근 위반으로
/// 꺼진 PC가 있었다 (DBR D086). 환경 변수 `WGPU_BACKEND`가 있으면 그것을 따른다.
fn graphics(wgpu: &mut eframe::egui_wgpu::WgpuConfiguration) {
    use eframe::wgpu::Backends;
    if cfg!(windows)
        && Backends::from_env().is_none()
        && let eframe::egui_wgpu::WgpuSetup::CreateNew(setup) = &mut wgpu.wgpu_setup
    {
        setup.instance_descriptor.backends = Backends::DX12 | Backends::GL;
    }
}

/// 기록·설정 파일 폴더: 실행 파일 폴더, macOS는 .app이 있는 폴더 (DBR D028).
fn program_dir() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_default();
    let mut dir = exe.parent().map_or_else(PathBuf::new, PathBuf::from);
    if dir.ends_with("Contents/MacOS") {
        // X.app/Contents/MacOS → X.app이 있는 폴더
        dir.pop();
        dir.pop();
        dir.pop();
    }
    dir
}

#[cfg(test)]
mod tests {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup};
    use eframe::wgpu::Backends;

    #[test]
    fn graphics_skip_vulkan_on_windows() {
        // 다른 PC(Intel UHD 600)에서 Vulkan을 여는 순간 접근 위반으로 꺼졌다 (DBR D086)
        let mut wgpu = WgpuConfiguration::default();
        super::graphics(&mut wgpu);
        let WgpuSetup::CreateNew(setup) = &wgpu.wgpu_setup else {
            panic!("새로 만드는 설정이어야 한다");
        };
        let backends = setup.instance_descriptor.backends;
        if cfg!(windows) && Backends::from_env().is_none() {
            assert_eq!(backends, Backends::DX12 | Backends::GL);
        }
    }
}
