//! The Chromium renderer on a real browser (skipped when none is installed): an opaque page comes back as BGRA, a transparent one keeps its
//! alpha, and the frame rate is what an NDI output can count on.

use std::time::Instant;

use relay_module_ndi::render::{available, Renderer};

/// A test that needs `tool` and cannot have it: a skip, or a failure where `RELAY_REQUIRE_TOOLS` names the tool.
fn without(tool: &str) {
    assert!(!std::env::var("RELAY_REQUIRE_TOOLS").is_ok_and(|r| r.split(',').any(|n| n == tool)), "{tool} is required here");
    eprintln!("skipped: {tool} is not installed"); // allow-skip: fails when RELAY_REQUIRE_TOOLS names the tool
}

fn page(body_style: &str, inner: &str) -> String {
    let html = format!("<html><body style='margin:0;{body_style}'>{inner}</body></html>");
    let enc: String = html.bytes().map(|b| format!("%{b:02X}")).collect();
    format!("data:text/html,{enc}")
}

fn px(f: &relay_module_ndi::render::Bgra, x: usize, y: usize) -> [u8; 4] {
    let i = (y * f.width + x) * 4;
    [f.data[i], f.data[i + 1], f.data[i + 2], f.data[i + 3]]
}

#[tokio::test(flavor = "multi_thread")]
async fn an_opaque_page_is_a_bgra_frame_of_the_asked_size() {
    if !available().is_empty() {
        without("chromium");
        return;
    }
    let r = Renderer::open(&page("background:rgb(255,0,0)", ""), 640, 360, false).await.expect("open");
    let f = r.frame().await.expect("frame");
    assert_eq!((f.width, f.height, f.data.len()), (640, 360, 640 * 360 * 4));
    let p = px(&f, 320, 180);
    assert!(p[2] > 230 && p[1] < 30 && p[0] < 30 && p[3] == 255, "red in BGRA order, opaque: {p:?}");
    r.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transparent_page_keeps_its_alpha() {
    if !available().is_empty() {
        without("chromium");
        return;
    }
    let r = Renderer::open(&page("background:transparent", "<div style='width:100px;height:100px;background:rgb(0,200,0)'></div>"), 640, 360, true).await.expect("open");
    let f = r.frame().await.expect("frame");
    assert_eq!(px(&f, 600, 300)[3], 0, "the page background is clear");
    let g = px(&f, 50, 50);
    assert!(g[1] > 180 && g[2] < 40 && g[3] == 255, "the square is opaque green: {g:?}");
    r.close().await;
}

/// The slowest frame rate that passes. A shared CI runner has no GPU and manages 5 to 10 frames a second, so there the test only shows
/// that frames keep coming; the rate an NDI output needs is held to on a developer's machine.
fn floor() -> f64 {
    if std::env::var_os("CI").is_some() {
        2.0
    } else {
        20.0
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn it_keeps_up_with_a_frame_rate() {
    if !available().is_empty() {
        without("chromium");
        return;
    }
    let r = Renderer::open(&page("background:#123", "<div style='width:50px;height:50px;background:#fa0;animation:m 1s linear infinite'></div><style>@keyframes m{to{margin-left:500px}}</style>"), 1280, 720, false).await.expect("open");
    let (n, t0) = (60, Instant::now());
    for _ in 0..n {
        r.frame_within(std::time::Duration::from_secs(2)).await.expect("frame");
    }
    let fps = f64::from(n) / t0.elapsed().as_secs_f64();
    eprintln!("720p opaque, animated: {fps:.1} frames a second");
    assert!(fps > floor(),"{fps} frames a second is too slow to send 30");
    r.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_still_page_gives_its_last_picture_again_so_the_output_keeps_sending() {
    if !available().is_empty() {
        without("chromium");
        return;
    }
    let r = Renderer::open(&page("background:rgb(0,0,255)", ""), 640, 360, false).await.expect("open");
    let first = r.frame_within(std::time::Duration::from_secs(2)).await.expect("frame");
    let again = r.frame_within(std::time::Duration::from_millis(100)).await.expect("the page did not change");
    assert_eq!((first.width, first.height), (again.width, again.height));
    assert_eq!(px(&again, 100, 100), px(&first, 100, 100));
    r.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_missing_browser_says_so() {
    let e = Renderer::open_with(std::path::Path::new("/nonexistent/chrome"), "about:blank", 320, 180, false).await.err().expect("an error");
    assert_eq!(e, "Chromium would not start.");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_that_dies_is_an_error_not_a_frozen_picture() {
    if !available().is_empty() {
        without("chromium");
        return;
    }
    let r = Renderer::open(&page("background:rgb(255,0,0)", ""), 640, 360, false).await.expect("open");
    r.frame_within(std::time::Duration::from_secs(2)).await.expect("frame");
    let pid = r.pid().expect("running").to_string();
    #[cfg(unix)]
    let killed = std::process::Command::new("kill").args(["-9", &pid]).status();
    #[cfg(windows)]
    let killed = std::process::Command::new("taskkill").args(["/F", "/PID", &pid]).status();
    assert!(killed.expect("kill").success());
    let end = Instant::now() + std::time::Duration::from_secs(5);
    while r.frame_within(std::time::Duration::from_millis(100)).await.is_ok() {
        assert!(Instant::now() < end, "the last picture was still being given");
    }
    r.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_error_page_is_not_a_picture() {
    use std::io::{Read, Write};
    if !available().is_empty() {
        without("chromium");
        return;
    }
    let closed = std::net::TcpListener::bind("127.0.0.1:0").expect("bind").local_addr().expect("address").port();
    let e = Renderer::open(&format!("http://127.0.0.1:{closed}/screen"), 320, 180, false).await.err().expect("nothing listens there");
    assert_eq!(e, "The page could not be loaded.");

    let server = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = server.local_addr().expect("address").port();
    std::thread::spawn(move || {
        for mut s in server.incoming().flatten() {
            let _ = s.read(&mut [0; 4096]);
            let _ = s.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Type: text/html\r\nContent-Length: 4\r\nConnection: close\r\n\r\nnope");
        }
    });
    let e = Renderer::open(&format!("http://127.0.0.1:{port}/gone"), 320, 180, false).await.err().expect("a 404");
    assert_eq!(e, "The page could not be loaded.");
}

#[test]
fn the_cost_of_chromium_is_the_browser_and_everything_under_it() {
    use relay_module_ndi::render::{parse_cpu_time, tree_cpu_seconds};
    assert_eq!(parse_cpu_time("0:01.50"), Some(1.5));
    assert_eq!(parse_cpu_time("01:02:03"), Some(3723.0));
    assert_eq!(parse_cpu_time("2-00:00:10"), Some(172_810.0));
    assert_eq!(parse_cpu_time("n/a"), None);
    let ps = "  1     0  9:00.00\n 10     1  0:01.00\n 11    10  0:02.00\n 12    11  0:00.50\n 20     1  5:00.00\n bad line\n";
    assert_eq!(tree_cpu_seconds(ps, 10), 3.5, "the browser, its child and its grandchild; not the unrelated process");
    assert_eq!(tree_cpu_seconds(ps, 99), 0.0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_transparent_page_keeps_its_alpha_and_its_frame_rate_through_the_screencast() {
    if !available().is_empty() {
        without("chromium");
        return;
    }
    let r = Renderer::open(&page("background:transparent", "<div style='width:100px;height:100px;background:rgb(0,200,0);animation:m 1s linear infinite'></div><style>@keyframes m{to{margin-left:400px}}</style>"), 1280, 720, true).await.expect("open");
    let f = r.frame_within(std::time::Duration::from_secs(2)).await.expect("frame");
    assert_eq!(px(&f, 1200, 700)[3], 0, "the page background stays clear through the screencast");
    let (n, t0) = (60, Instant::now());
    let mut opaque = 0;
    for _ in 0..n {
        let f = r.frame_within(std::time::Duration::from_secs(2)).await.expect("frame");
        opaque += usize::from(px(&f, 1200, 700)[3] == 0);
    }
    let fps = f64::from(n) / t0.elapsed().as_secs_f64();
    eprintln!("720p transparent, animated: {fps:.1} frames a second");
    assert_eq!(opaque, n as usize, "every frame keeps its clear background");
    assert!(fps > floor(), "{fps} frames a second is too slow to send 30");
    r.close().await;
}
