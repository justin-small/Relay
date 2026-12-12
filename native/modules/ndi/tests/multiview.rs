use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use relay_module_ndi::analysis::Analyzer;
use relay_module_ndi::font;
use relay_module_ndi::multiview::{cells, countdown_text, fit_width, layout, seconds_until, Canvas, Clock, Env, Multiviews};
use relay_module_ndi::pool::{Changes, Lease, Pool};
use relay_module_ndi::settings::clean_settings;
use relay_module_ndi::viewer::{Frames, Limits};
use relay_module_ndi::watch::{Ctx, Watch};
use relay_ndi::picture::to_rgb;
use relay_ndi::watch::Kind;
use serde_json::{json, Value};

#[test]
fn layouts_have_the_boxes_python_drew() {
    assert_eq!(cells("2x2").len(), 4);
    assert_eq!(cells("3x3").len(), 9);
    assert_eq!(cells("4x4").len(), 16);
    let one_five = cells("1+5");
    assert_eq!((one_five.len(), one_five[0]), (6, (0, 0, 2, 2)), "one big box and five small, the big one first");
    assert_eq!(cells("1+7").len(), 8);
    assert!(cells("5x5").is_empty() && layout("5x5").is_none());
    let mut seen = std::collections::HashSet::new();
    for (c, r, w, h) in cells("1+7") {
        for y in r..r + h {
            for x in c..c + w {
                assert!(seen.insert((x, y)), "no two boxes cover the same cell");
            }
        }
    }
    assert_eq!(seen.len(), 16, "every cell is covered");
}

#[test]
fn countdowns_and_the_clock_read_like_python() {
    assert_eq!(countdown_text(0.0), "Starting");
    assert_eq!(countdown_text(3725.9), "1:02:05");
    assert_eq!(seconds_until("10:30", 10 * 3600 + 29 * 60), 60);
    assert_eq!(seconds_until("10:30", 10 * 3600 + 30 * 60), 86400, "already reads that time: tomorrow");
    assert_eq!(Clock { secs_of_day: 0 }.text(), "12:00:00 AM");
    assert_eq!(Clock { secs_of_day: 13 * 3600 + 5 * 60 + 9 }.text(), "1:05:09 PM");
    assert_eq!(Clock { secs_of_day: 12 * 3600 }.text(), "12:00:00 PM");
}

#[test]
fn text_is_measured_and_drawn() {
    assert_eq!(font::width("", 3), 0);
    assert_eq!(font::width("ab", 1), 11);
    assert_eq!(font::width("ab", 2), 22);
    let mut lit = 0;
    font::draw("A", 1, |x, y| {
        assert!(x < 5 && y < 8);
        lit += 1;
    });
    assert!(lit > 8, "a letter has pixels");
    let mut c = Canvas::new(60, 20);
    c.text("Hi 12", 2, 2, 1, [255, 255, 255]);
    assert!(c.rgb.chunks(3).any(|p| p == [255, 255, 255]));
    let mut unknown = 0;
    font::draw("\u{e9}", 1, |_, _| unknown += 1);
    let mut q = 0;
    font::draw("?", 1, |_, _| q += 1);
    assert_eq!(unknown, q, "anything outside ASCII is drawn as a question mark");
}

#[test]
fn a_picture_is_scaled_down_to_fit_and_never_up() {
    let drawn = |sw: usize, sh: usize, w, h| {
        let got = to_rgb(&vec![9; sw * sh * 4], sw, sh, "RGBX", fit_width(sw, sh, w, h)).expect("a picture");
        (got.width, got.height)
    };
    assert_eq!(drawn(200, 100, 100, 100), (100, 50));
    assert_eq!(drawn(100, 200, 100, 100), (50, 100));
    assert_eq!(drawn(10, 10, 100, 100), (10, 10));
    assert_eq!(drawn(1920, 1080, 636, 100), (177, 100), "one pass, and never taller than the box");
}

#[test]
fn a_picture_hanging_off_the_canvas_is_clipped() {
    let red = [224, 49, 49].repeat(4 * 4);
    for (x, y, lit) in [(0, 0, 16), (-2, -1, 6), (8, 8, 4), (-4, 0, 0), (10, 0, 0), (0, -9, 0), (0, 12, 0)] {
        let mut c = Canvas::new(10, 10);
        c.paste(&red, 4, 4, x, y);
        assert_eq!(red_pixels(&c), lit, "at {x},{y}");
        c.clear();
        assert_eq!(c.rgb, Canvas::new(10, 10).rgb);
    }
}

#[test]
fn nothing_is_composed_while_no_browser_is_waiting() {
    let drawn = Arc::new(AtomicUsize::new(0));
    let mut e = env(json!({"view_fps": 30, "multiviews": [{"id": "m", "name": "M", "layout": "2x2", "boxes": [{"kind": "clock"}]}]}));
    let count = Arc::clone(&drawn);
    e.clock = Arc::new(move || {
        count.fetch_add(1, Ordering::SeqCst);
        Clock { secs_of_day: 0 }
    });
    let mvs = Multiviews::new(e);
    mvs.open("m").expect("open");
    std::thread::sleep(Duration::from_millis(150)); // allow-sleep: shows no picture is composed
    assert_eq!(drawn.load(Ordering::SeqCst), 0);
    mvs.close_all();
}

fn env(settings: Value) -> Env {
    let changes = Arc::new(Changes::default());
    let analysis = Arc::new(Analyzer::new(std::env::temp_dir().join("relay-ndi-mv-test")));
    let pool = Pool::with_opener(changes, Some(Arc::clone(&analysis)), Arc::new(|_, _| Err("no such source".to_owned())));
    let s = clean_settings(&settings);
    let limits = Limits::from_settings(&s);
    Env { pool, analysis, limits: Arc::new(move || limits), settings: Arc::new(move || s.clone()), clock: Arc::new(|| Clock { secs_of_day: 9 * 3600 }), cameras: Arc::new(Vec::new), service_start: Arc::new(|| None), now: Arc::new(|| 0.0), lent: Arc::new(|_, _, _| None) }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_multiview_is_composed_once_and_every_browser_gets_the_same_jpeg() {
    let mvs = Multiviews::new(env(json!({"view_fps": 30, "view_width": 640, "multiviews": [
        {"id": "wall", "name": "Wall", "layout": "2x2", "boxes": [
            {"kind": "source", "source": "CAM (1)", "label": "Camera", "meter": true}, {"kind": "clock"}, {"kind": "timer", "at": "10:30"}, {"kind": "empty"}]}]})));
    assert!(mvs.open("nope").is_none(), "no such multiview");
    let a = mvs.open("wall").expect("open");
    let b = mvs.open("wall").expect("join");
    assert!(Arc::ptr_eq(&a, &b), "one compositor however many browsers");
    assert_eq!(mvs.count().get("wall"), Some(&2));
    let (seq, jpeg) = a.next(0, Duration::from_secs(5)).await.expect("a composed picture");
    assert!(seq >= 1 && jpeg.windows(2).any(|w| w == [0xFF, 0xD8]));
    mvs.close(&a);
    assert_eq!(mvs.count().get("wall"), Some(&1), "one browser is still watching");
    mvs.close(&b);
    assert!(mvs.count().is_empty(), "the last one leaving closes it");
    mvs.close_all();
}

#[test]
fn a_composed_picture_shows_no_signal_where_nothing_arrives() {
    let mvs = Multiviews::new(env(json!({"multiviews": [{"id": "m", "name": "M", "layout": "2x2", "boxes": [{"kind": "source", "source": "X"}]}]})));
    let c = mvs.open("m").expect("open");
    let e = env(json!({}));
    let picture = c.compose(&e);
    assert_eq!((picture.w, picture.h), (1280, 720));
    assert!(picture.rgb.chunks(3).any(|p| p == [235, 235, 235]), "the words No signal are drawn in the text colour");
    mvs.close_all();
}

struct Fake {
    cfg: Mutex<Value>,
    problem: Mutex<Vec<(Kind, String)>>,
    in_service: Mutex<bool>,
    changed: AtomicUsize,
    stage: Mutex<Vec<(String, bool)>>,
}

impl Ctx for Fake {
    fn settings(&self) -> Value {
        self.cfg.lock().map_or_default(|c| c.clone())
    }
    fn auto(&self) -> Vec<String> {
        vec!["AUTO".to_owned()]
    }
    fn problems(&self, _: &str, _: bool) -> Vec<(Kind, String)> {
        self.problem.lock().map_or_default(|p| p.clone())
    }
    fn acquire(&self, _: &str) -> Option<Lease> {
        None
    }
    fn in_service(&self, _: &str) -> bool {
        self.in_service.lock().is_ok_and(|b| *b)
    }
    fn changed(&self) {
        self.changed.fetch_add(1, Ordering::SeqCst);
    }
    fn stage(&self, why: &str, on: bool) {
        self.stage.lock().expect("lock").push((why.to_owned(), on));
    }
}

fn fake(cfg: Value) -> Fake {
    Fake { cfg: Mutex::new(cfg), problem: Mutex::default(), in_service: Mutex::new(true), changed: AtomicUsize::new(0), stage: Mutex::default() }
}

#[test]
fn the_watch_raises_a_problem_only_after_the_hold_and_clears_it_later() {
    let w = Watch::new();
    let f = fake(json!({"on": true, "auto": false, "sources": ["CAM"], "hold": 10, "schedule": "", "sound": true}));
    *f.problem.lock().expect("lock") = vec![(Kind::Offline, "CAM is offline".to_owned())];
    w.tick(100.0, &f);
    w.tick(105.0, &f);
    assert!(w.active().is_empty(), "a blip raises nothing");
    w.tick(111.0, &f);
    assert_eq!(w.active().first().map(|a| a["text"].clone()), Some(json!("CAM is offline")));
    assert_eq!(f.changed.load(Ordering::SeqCst), 1, "the page is told once, when it is raised");
    f.problem.lock().expect("lock").clear();
    w.tick(112.0, &f);
    assert_eq!(w.active().len(), 1, "gone for a moment is not cleared");
    w.tick(118.0, &f);
    assert!(w.active().is_empty());
    assert_eq!(f.changed.load(Ordering::SeqCst), 2);
    assert_eq!(*f.stage.lock().expect("lock"), vec![("CAM is offline".to_owned(), true), (String::new(), false)], "the stage alert flashes with the problem and stops when it clears");
}

#[test]
fn only_the_first_problem_in_a_quiet_moment_flashes_the_stage_alert() {
    let w = Watch::new();
    let f = fake(json!({"on": true, "auto": false, "sources": ["A", "B"], "hold": 3, "schedule": "", "sound": false}));
    *f.problem.lock().expect("lock") = vec![(Kind::Offline, "offline".to_owned())];
    w.tick(0.0, &f);
    w.tick(4.0, &f);
    assert_eq!(f.stage.lock().expect("lock").len(), 1, "two sources raised together flash it once");
    *f.cfg.lock().expect("lock") = json!({"on": true, "auto": false, "sources": ["A", "B", "C"], "hold": 3, "schedule": "", "sound": false});
    w.tick(10.0, &f);
    w.tick(14.0, &f);
    assert_eq!(f.stage.lock().expect("lock").len(), 1, "a problem while another is active does not flash it again");
}

#[test]
fn the_watch_follows_its_switch_the_schedule_and_the_auto_list() {
    let w = Watch::new();
    let f = fake(json!({"on": false, "auto": true, "sources": ["A"], "hold": 3, "schedule": "schedule:relay:x", "sound": false}));
    *f.problem.lock().expect("lock") = vec![(Kind::Frames, "bad".to_owned())];
    w.tick(0.0, &f);
    w.tick(10.0, &f);
    assert!(w.active().is_empty(), "switched off watches nothing");
    *f.cfg.lock().expect("lock") = json!({"on": true, "auto": true, "sources": ["A"], "hold": 3, "schedule": "schedule:relay:x", "sound": false});
    *f.in_service.lock().expect("lock") = false;
    w.tick(20.0, &f);
    w.tick(30.0, &f);
    assert!(w.active().is_empty(), "outside its schedule it watches nothing");
    *f.in_service.lock().expect("lock") = true;
    w.tick(40.0, &f);
    w.tick(50.0, &f);
    let sources: Vec<Value> = w.active().iter().map(|a| a["source"].clone()).collect();
    assert_eq!(sources, vec![json!("A"), json!("AUTO")], "saved sources and the ones the booth relies on");
    let snap = w.snapshot(&f.settings(), &f.auto());
    assert_eq!((snap["in_service"].clone(), snap["relied"].clone()), (json!(true), json!(["A", "AUTO"])));
    *f.cfg.lock().expect("lock") = json!({"on": false, "auto": true, "sources": [], "hold": 3, "schedule": "", "sound": false});
    w.tick(60.0, &f);
    assert!(w.active().is_empty(), "turning it off clears what was raised");
    assert!(!w.stop());
}

fn env_with(settings: Value, cameras: Vec<Value>, start: Option<f64>) -> Env {
    let mut e = env(settings);
    e.cameras = Arc::new(move || cameras.clone());
    e.service_start = Arc::new(move || start);
    e.now = Arc::new(|| 1000.0);
    e
}

fn red_pixels(p: &relay_module_ndi::multiview::Canvas) -> usize {
    p.rgb.chunks(3).filter(|c| *c == [224, 49, 49]).count()
}

#[test]
fn a_source_on_program_has_a_red_border_and_one_on_preview_a_green_one() {
    let cfg = json!({"tally": {"CAM": 2}, "multiviews": [{"id": "m", "name": "M", "layout": "2x2", "boxes": [{"kind": "source", "source": "CAM"}]}]});
    let none = env_with(cfg.clone(), vec![], None);
    let mvs = Multiviews::new(env_with(cfg.clone(), vec![], None));
    let c = mvs.open("m").expect("open");
    assert_eq!(red_pixels(&c.compose(&none)), 0, "no tally, no border");
    let program = env_with(cfg.clone(), vec![json!({"n": 2, "program": true, "preview": true})], None);
    assert!(red_pixels(&c.compose(&program)) > 1000, "program wins over preview");
    let preview = env_with(cfg.clone(), vec![json!({"n": 2, "program": false, "preview": true})], None);
    let p = c.compose(&preview);
    assert_eq!(red_pixels(&p), 0);
    assert!(p.rgb.chunks(3).filter(|c| *c == [47, 158, 68]).count() > 1000);
    let other = env_with(cfg, vec![json!({"n": 3, "program": true, "preview": false})], None);
    assert_eq!(red_pixels(&c.compose(&other)), 0, "another camera's tally is not this source's");
    mvs.close_all();
}

#[test]
fn the_service_timer_counts_down_to_the_plans_next_start() {
    let cfg = json!({"multiviews": [{"id": "m", "name": "M", "layout": "2x2", "boxes": [{"kind": "timer", "mode": "service"}]}]});
    let mvs = Multiviews::new(env(cfg.clone()));
    let c = mvs.open("m").expect("open");
    let none = c.compose(&env_with(cfg.clone(), vec![], None));
    let soon = c.compose(&env_with(cfg, vec![], Some(1000.0 + 3725.0)));
    assert_ne!(none.rgb, soon.rgb, "a start time changes the box from the words No service time to a countdown");
    mvs.close_all();
}
