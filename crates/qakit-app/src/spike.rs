//! 1단계 확인용 창 (gpui 위험 확인).
//!
//! gpui가 qakit에 필요한 것을 감당하는지 확인하는 창 하나를 띄워요. 앱 셸과 따로 남겨 둬요.
//! - 실시간 화면: simscreen이 내는 `[4바이트 big-endian 길이][JPEG]` 줄기(또는 합성 60fps 줄기)를
//!   백그라운드 스레드에서 풀어 마지막 한 장만 그리고, 바꿀 때마다 지난 이미지를 아틀라스에서 지워요.
//! - 메뉴 막대 아이콘(tray-icon), YAML 편집기(gpui-component), 다이얼로그
//! - 창을 모두 닫아도 앱이 남는지(gpui는 `cx.quit()`을 부를 때만 끝나요)
//!
//! 실행: `cargo run -p qakit-app -- --spike <시뮬레이터 UDID>` 또는 `cargo run -p qakit-app -- --synthetic`

use std::io::{BufReader, Read};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    actions, div, img, point, prelude::*, px, size, App, Bounds, Context, Entity, ImageSource,
    KeyBinding, ObjectFit, RenderImage, SharedString, Window, WindowBounds, WindowKind,
    WindowOptions,
};
use gpui_component::button::Button;
use gpui_component::input::{Editor, EditorState};
use gpui_component::{Root, WindowExt};
use gpui_platform::application;
use image::{Frame, RgbImage};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::TrayIconBuilder;

actions!(qakit_spike, [CloseWindow, Quit]);

const SAMPLE_SCENARIO: &str = "# 로그인 확인\nname: login-check\ntags: [smoke]\nsteps:\n  - relaunch: true\n  - tap: LoginView.loginButton\n  - wait: { id: HomeView.title, timeout: 10 }\n  - see: \"환영해요\"\n";

/// 프레임을 만드는 스레드와 화면이 함께 보는 마지막 한 장.
#[derive(Default)]
struct LatestFrame {
    image: Mutex<Option<Arc<RenderImage>>>,
    produced: AtomicU64,
}

/// 프레임 줄기의 출처.
enum FrameSource {
    Simscreen { udid: String },
    Synthetic,
}

struct SpikeWindow {
    latest: Arc<LatestFrame>,
    shown: Option<Arc<RenderImage>>,
    shown_count: u64,
    dropped_images: u64,
    fps: f32,
    fps_window: (Instant, u64),
    source_label: SharedString,
    editor: Entity<EditorState>,
    /// render()가 실제로 불린 횟수. 창이 가려지면 macOS가 그리기를 멈춰서 측정이 유효한지 이것으로 봐요.
    render_count: u64,
    render_log: (Instant, u64),
    /// 다이얼로그 실험: QAKIT_SPIKE_DIALOG=1이면 처음 그릴 때 다이얼로그를 한 번 띄워요.
    should_open_dialog: bool,
}

impl SpikeWindow {
    fn new(
        source_label: SharedString,
        latest: Arc<LatestFrame>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        eprintln!("창 화면을 만들었어요: {source_label}");
        // QAKIT_SPIKE_YAML에 .qa.yml 경로를 주면 그 파일을 열어요.
        let scenario = std::env::var("QAKIT_SPIKE_YAML")
            .ok()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_else(|| SAMPLE_SCENARIO.to_string());
        let editor = cx.new(|cx| {
            EditorState::new(window, cx)
                .language("yaml")
                .default_value(scenario)
        });

        // 화면 갱신 주기(약 120Hz)마다 새 프레임이 있는지 봐요.
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(8))
                .await;
            let alive = this
                .update(cx, |this, cx| this.take_latest_frame(cx))
                .is_ok();
            if !alive {
                break;
            }
        })
        .detach();

        Self {
            latest,
            shown: None,
            shown_count: 0,
            dropped_images: 0,
            fps: 0.0,
            fps_window: (Instant::now(), 0),
            source_label,
            editor,
            render_count: 0,
            render_log: (Instant::now(), 0),
            should_open_dialog: std::env::var_os("QAKIT_SPIKE_DIALOG").is_some(),
        }
    }

    /// 새 프레임이 있으면 바꿔 끼우고, 지난 이미지를 모든 창의 아틀라스에서 지워요.
    fn take_latest_frame(&mut self, cx: &mut Context<Self>) {
        let Some(next) = self.latest.image.lock().unwrap().take() else {
            return;
        };
        if let Some(previous) = self.shown.replace(next) {
            // 대조 실험: QAKIT_SPIKE_NO_DROP=1이면 지우지 않아 아틀라스가 얼마나 느는지 봐요.
            if std::env::var_os("QAKIT_SPIKE_NO_DROP").is_none() {
                cx.drop_image(previous, None);
                self.dropped_images += 1;
            }
        }
        self.shown_count += 1;
        let (logged_at, logged_count) = self.render_log;
        if logged_at.elapsed() >= Duration::from_secs(30) {
            let seconds = logged_at.elapsed().as_secs_f32();
            eprintln!(
                "30초 그리기: {:.1}fps (그린 횟수 {}), 지운 이미지 누적 {}",
                (self.render_count - logged_count) as f32 / seconds,
                self.render_count - logged_count,
                self.dropped_images
            );
            self.render_log = (Instant::now(), self.render_count);
        }
        let (started, count) = self.fps_window;
        let elapsed = started.elapsed().as_secs_f32();
        if elapsed >= 1.0 {
            self.fps = (self.shown_count - count) as f32 / elapsed;
            self.fps_window = (Instant::now(), self.shown_count);
        }
        cx.notify();
    }
}

impl Render for SpikeWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count += 1;
        if self.should_open_dialog {
            // 그리는 도중에 열면 Root가 다시 그려지지 않아서, 1초 뒤 그리기 밖에서 열어요.
            self.should_open_dialog = false;
            cx.spawn_in(window, async move |_, cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = cx.update(|window, cx| {
                    window.open_dialog(cx, |dialog, _, _| {
                        dialog
                            .title("확인")
                            .child("gpui-component 다이얼로그가 떠요")
                    });
                    eprintln!("다이얼로그를 열었어요");
                });
            })
            .detach();
        }
        let produced = self.latest.produced.load(Ordering::Relaxed);
        let status = format!(
            "{} · 화면 {:.0}fps · 받은 프레임 {} · 그린 프레임 {} · 지운 이미지 {}",
            self.source_label, self.fps, produced, self.shown_count, self.dropped_images
        );
        let screen = match &self.shown {
            Some(image) => img(ImageSource::from(image.clone()))
                .size_full()
                .object_fit(ObjectFit::Contain)
                .into_any_element(),
            None => div().child("프레임을 기다리는 중이에요").into_any_element(),
        };

        div()
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .child(div().text_sm().child(status))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_3()
                    .flex_1()
                    .child(div().w(px(360.0)).h_full().child(screen))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .flex_1()
                            .child(Editor::new(&self.editor).h(px(420.0)))
                            .child(
                                Button::new("open-dialog")
                                    .label("다이얼로그 띄우기")
                                    .on_click(cx.listener(|_, _, window, cx| {
                                        window.open_dialog(cx, |dialog, _, _| {
                                            dialog
                                                .title("확인")
                                                .child("gpui-component 다이얼로그가 떠요")
                                        });
                                    })),
                            ),
                    ),
            )
    }
}

/// simscreen을 띄워 프레임 줄기를 읽어요. simscreen은 `make`처럼 qakit이 swiftc로 빌드한 것을 써요.
fn spawn_simscreen(udid: &str) -> std::io::Result<Child> {
    // 빌드한 맥의 경로를 바이너리에 넣지 않게, 도구 폴더는 실행할 때 찾아요.
    let simscreen = std::env::var("QAKIT_SIMSCREEN").unwrap_or_else(|_| {
        crate::kit::dir()
            .join("Tools/simscreen/.build/simscreen")
            .display()
            .to_string()
    });
    Command::new(simscreen)
        .args([udid, "--fps", "60", "--width", "440", "--quality", "0.7"])
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
}

/// JPEG 한 장을 gpui가 쓰는 BGRA 이미지로 바꿔요.
fn decode_jpeg(jpeg: &[u8]) -> Option<Arc<RenderImage>> {
    let mut rgba = image::load_from_memory_with_format(jpeg, image::ImageFormat::Jpeg)
        .ok()?
        .into_rgba8();
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new([Frame::new(rgba)])))
}

/// 프레임 스레드: 출처에서 JPEG를 읽어 풀고 마지막 한 장 자리에 넣어요. 화면이 늦으면 지난 것은 버려져요.
fn start_frames(source: FrameSource, latest: Arc<LatestFrame>) -> Option<Child> {
    match source {
        FrameSource::Simscreen { udid } => {
            let mut child = match spawn_simscreen(&udid) {
                Ok(child) => child,
                Err(error) => {
                    eprintln!("simscreen을 띄우지 못했어요: {error}");
                    return None;
                }
            };
            let stdout = child.stdout.take()?;
            std::thread::spawn(move || {
                let mut reader = BufReader::new(stdout);
                let mut length = [0u8; 4];
                while reader.read_exact(&mut length).is_ok() {
                    let mut jpeg = vec![0u8; u32::from_be_bytes(length) as usize];
                    if reader.read_exact(&mut jpeg).is_err() {
                        break;
                    }
                    if let Some(image) = decode_jpeg(&jpeg) {
                        *latest.image.lock().unwrap() = Some(image);
                        latest.produced.fetch_add(1, Ordering::Relaxed);
                    }
                }
                eprintln!("simscreen 줄기가 끝났어요");
            });
            Some(child)
        }
        FrameSource::Synthetic => {
            std::thread::spawn(move || {
                let (width, height) = (440u32, 956u32);
                let mut tick = 0u32;
                let mut next = Instant::now();
                loop {
                    let mut rgb = RgbImage::new(width, height);
                    for (x, y, pixel) in rgb.enumerate_pixels_mut() {
                        let band = ((y + tick * 4) / 40) % 2;
                        pixel.0 = [
                            (x * 255 / width) as u8,
                            (tick % 255) as u8,
                            if band == 0 { 200 } else { 40 },
                        ];
                    }
                    let mut jpeg = Vec::new();
                    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 70);
                    // JPEG에는 알파가 없어서 RGB로 만들어요.
                    match rgb.write_with_encoder(encoder) {
                        Ok(()) => {
                            if let Some(image) = decode_jpeg(&jpeg) {
                                *latest.image.lock().unwrap() = Some(image);
                                latest.produced.fetch_add(1, Ordering::Relaxed);
                            }
                        }
                        Err(error) => eprintln!("합성 프레임을 JPEG로 만들지 못했어요: {error}"),
                    }
                    tick = tick.wrapping_add(1);
                    next += Duration::from_micros(16_667);
                    if let Some(wait) = next.checked_duration_since(Instant::now()) {
                        std::thread::sleep(wait);
                    } else {
                        next = Instant::now();
                    }
                }
            });
            None
        }
    }
}

fn open_spike_window(source_label: SharedString, latest: Arc<LatestFrame>, cx: &mut App) {
    // 측정 실험: QAKIT_SPIKE_ON_TOP=1이면 작은 창을 화면 왼쪽 위에 늘 위로 띄워 가려지지 않게 해요.
    let on_top = std::env::var_os("QAKIT_SPIKE_ON_TOP").is_some();
    let bounds = match cx.primary_display().filter(|_| on_top) {
        Some(display) => {
            let screen = display.bounds();
            eprintln!("주 화면 bounds: {screen:?}");
            Bounds::new(
                screen.origin + point(px(16.0), px(40.0)),
                size(px(820.0), px(560.0)),
            )
        }
        None => Bounds::centered(None, size(px(1000.0), px(760.0)), cx),
    };
    cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            kind: if on_top {
                WindowKind::Floating
            } else {
                WindowKind::Normal
            },
            // 실시간 화면은 다른 앱을 보고 있어도 60fps로 그려야 해서 비활성 창 제한(기본 약 30fps)을 꺼요.
            inactive_frame_interval: None,
            ..Default::default()
        },
        move |window, cx| {
            let view = cx.new(|cx| SpikeWindow::new(source_label, latest, window, cx));
            cx.new(|cx| Root::new(view, window, cx))
        },
    )
    .detach_and_log_err(cx);
}

/// `--synthetic`이면 합성 60fps, 아니면 `argument`를 시뮬레이터 UDID로 보고 simscreen 줄기를 그려요.
pub fn run(argument: String) {
    let (source, label) = if argument == "--synthetic" {
        (FrameSource::Synthetic, SharedString::from("합성 60fps"))
    } else {
        let label = SharedString::from(format!("simscreen {argument}"));
        (FrameSource::Simscreen { udid: argument }, label)
    };

    let latest = Arc::new(LatestFrame::default());
    let child = Arc::new(Mutex::new(start_frames(source, latest.clone())));

    application().run(move |cx: &mut App| {
        gpui_component::init(cx);
        cx.bind_keys([
            KeyBinding::new("cmd-w", CloseWindow, None),
            KeyBinding::new("cmd-q", Quit, None),
        ]);
        let child_on_quit = child.clone();
        cx.on_action(move |_: &Quit, cx| {
            if let Some(mut child) = child_on_quit.lock().unwrap().take() {
                let _ = child.kill();
            }
            cx.quit();
        });

        // 메뉴 막대 아이콘. gpui 본체에는 트레이 API가 없어서 tray-icon으로 붙여 봐요(D-12).
        let menu = Menu::new();
        let open_item = MenuItem::new("창 열기", true, None);
        let quit_item = MenuItem::new("종료", true, None);
        let tray = match menu.append_items(&[&open_item, &quit_item]) {
            Ok(()) => TrayIconBuilder::new()
                .with_menu(Box::new(menu))
                .with_title("QA")
                .with_tooltip("QA Kit")
                .build()
                .map_err(|error| error.to_string()),
            Err(error) => Err(error.to_string()),
        };
        match tray {
            Ok(tray) => {
                // 앱이 끝날 때까지 아이콘을 붙잡아 둬요.
                Box::leak(Box::new(tray));
                eprintln!("메뉴 막대 아이콘을 띄웠어요");
            }
            Err(error) => eprintln!("메뉴 막대 아이콘을 띄우지 못했어요: {error}"),
        }
        let (open_id, quit_id) = (open_item.id().clone(), quit_item.id().clone());
        let latest_for_menu = latest.clone();
        let child_for_menu = child.clone();
        cx.spawn(async move |cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            while let Ok(event) = MenuEvent::receiver().try_recv() {
                if event.id == open_id {
                    let latest = latest_for_menu.clone();
                    cx.update(|cx| open_spike_window("다시 연 창".into(), latest, cx));
                } else if event.id == quit_id {
                    if let Some(mut child) = child_for_menu.lock().unwrap().take() {
                        let _ = child.kill();
                    }
                    cx.update(|cx| cx.quit());
                }
            }
        })
        .detach();

        cx.on_window_closed(|cx, _| {
            eprintln!(
                "창이 닫혔어요. 남은 창 {}개, 앱은 계속 돌아요",
                cx.windows().len()
            )
        })
        .detach();

        // 창 닫기 실험: QAKIT_SPIKE_CLOSE_TEST=1이면 5초 뒤 모든 창을 닫고, 다시 5초 뒤 새 창을 열어요.
        if std::env::var_os("QAKIT_SPIKE_CLOSE_TEST").is_some() {
            let latest_for_test = latest.clone();
            cx.spawn(async move |cx| {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                cx.update(|cx| {
                    for handle in cx.windows() {
                        let _ = handle.update(cx, |_, window, _| window.remove_window());
                    }
                });
                cx.background_executor().timer(Duration::from_secs(5)).await;
                cx.update(|cx| {
                    open_spike_window("닫은 뒤 다시 연 창".into(), latest_for_test, cx);
                    eprintln!("창을 다시 열었어요. 창 {}개", cx.windows().len());
                });
            })
            .detach();
        }

        open_spike_window(label, latest, cx);
        cx.activate(true);
    });
}
