//! `BusR` — 서울시내버스 노선 운행기록 수집 프로그램 (Rust판) 실행 파일.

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

use std::path::{Path, PathBuf};
use std::time::Instant;

use busr_core::config::Config;

/// 창 위치 파일의 폴더 이름 (Windows `%APPDATA%\BusR\data`, macOS `~/Library/Application Support/BusR`). 판 번호를 넣지 않는다
const APP_ID: &str = "BusR";

fn main() -> eframe::Result {
    // 진단: 환경 변수 BUSR_DIAG가 있으면 실행부터의 시간과 느린 화면을 로그에 남긴다 (DBR D054)
    let diag = std::env::var_os("BUSR_DIAG").map(|_| app::Diag::new(Instant::now()));
    let title = format!("BusR v{}", env!("CARGO_PKG_VERSION"));
    let dir = program_dir();
    let mut viewport = eframe::egui::ViewportBuilder::default()
        .with_title(&title)
        .with_app_id(APP_ID)
        .with_inner_size([1350.0, 1000.0])
        .with_min_inner_size(app::MIN_WINDOW);
    // 넣어 둔 그림이라 실패하지 않는다 (images 시험이 확인)
    if let Ok(icon) = eframe::icon_data::from_png_bytes(images::WINDOW_ICON) {
        viewport = viewport.with_icon(icon);
    }
    let mut options = eframe::NativeOptions {
        viewport,
        // 창 위치·크기: 사용자 앱 데이터 폴더의 app.ron. eframe이 모니터 목록에 맞춰 복원한다 (화면 밖이면 안으로, DBR D061 수정)
        persist_window: true,
        ..Default::default()
    };
    graphics(&mut options.wgpu_options);
    if let Some(data) = eframe::storage_dir(APP_ID) {
        move_window_file(&dir.join("Seoul_Bus_Window.ron"), &data);
    }
    // 창을 띄우기 전에 읽는다 (화면 스레드가 돌기 시작한 뒤에는 파일을 읽지 않는다)
    let config_path = settings_path(&dir, "busr.ini", "Seoul_Bus_Config.ini");
    let config = Config::load(&config_path);
    let fonts = app::load_fonts();
    eframe::run_native(
        &title,
        options,
        Box::new(move |cc| {
            let app = app::App::new(cc, dir, config_path, config, fonts, diag);
            app.load_keys();
            Ok(Box::new(app))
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

/// 실행 파일 옆에 있던 창 위치 파일을 앱 데이터 폴더로 옮긴다. 드라이브가 다를 수 있어 복사한 뒤 지운다.
/// 실패하면 창 크기만 처음 값이 되므로 넘어간다 (DBR D163).
fn move_window_file(old: &Path, data: &Path) {
    let new = data.join("app.ron");
    if !old.exists() {
        return;
    }
    if new.exists() || (std::fs::create_dir_all(data).is_ok() && std::fs::copy(old, &new).is_ok()) {
        let _ = std::fs::remove_file(old);
    }
}

/// 설정 파일 경로. 새 이름이 없고 옛 이름이 있으면 이름을 바꿔 이어 쓰고, 못 바꾸면 옛 파일을 쓴다 (DBR D163).
fn settings_path(dir: &Path, name: &str, old: &str) -> PathBuf {
    let (path, old) = (dir.join(name), dir.join(old));
    if !path.exists() && old.exists() && std::fs::rename(&old, &path).is_err() {
        return old;
    }
    path
}

#[cfg(test)]
mod tests {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup};
    use eframe::wgpu::Backends;

    #[test]
    fn old_settings_are_renamed_once() {
        let dir = std::env::temp_dir().join(format!("busr-settings-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("시험 폴더");
        let (new, old) = (dir.join("a.ini"), dir.join("b.ini"));
        assert_eq!(
            super::settings_path(&dir, "a.ini", "b.ini"),
            new,
            "처음 설치"
        );
        assert!(!new.exists());
        std::fs::write(&old, "옛 설정").expect("쓰기");
        assert_eq!(super::settings_path(&dir, "a.ini", "b.ini"), new);
        assert!(!old.exists(), "이름을 바꿈");
        std::fs::write(&old, "다른 것").expect("쓰기");
        assert_eq!(super::settings_path(&dir, "a.ini", "b.ini"), new);
        let kept = std::fs::read_to_string(&new).expect("읽기");
        assert_eq!(kept, "옛 설정", "새 파일이 있으면 그대로 둠");
        std::fs::remove_dir_all(&dir).expect("정리");
    }

    #[test]
    fn old_window_file_moves_to_app_data() {
        let dir = std::env::temp_dir().join(format!("busr-window-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("시험 폴더");
        let (old, data) = (dir.join("old.ron"), dir.join("앱/data"));
        super::move_window_file(&old, &data);
        assert!(!data.exists(), "옛 파일이 없으면 아무것도 안 함");
        for text in ["창 1", "창 2"] {
            std::fs::write(&old, text).expect("쓰기");
            super::move_window_file(&old, &data);
            assert!(!old.exists());
            let kept = std::fs::read_to_string(data.join("app.ron")).expect("읽기");
            assert_eq!(kept, "창 1", "이미 있으면 그대로 둠");
        }
        std::fs::remove_dir_all(&dir).expect("정리");
    }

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
