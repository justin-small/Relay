use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

use relay_module_ndi::pool::{Changes, Pool};
use relay_ndi::recv::Bandwidth;
use relay_module_ndi::viewer::{part, Limits, Viewers, BOUNDARY};

fn failing_pool(opened: Arc<AtomicUsize>) -> (Arc<Pool>, Arc<Changes>) {
    let changes = Arc::new(Changes::default());
    let pool = Pool::with_opener(Arc::clone(&changes), None, Arc::new(move |_, _| {
        opened.fetch_add(1, Ordering::SeqCst);
        Err("no such source".to_owned())
    }));
    (pool, changes)
}

fn wait_for(what: &str, mut f: impl FnMut() -> bool) {
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while !f() {
        assert!(std::time::Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10)); // allow-sleep: polls a flag a thread sets
    }
}

#[test]
fn one_receiver_however_many_listeners() {
    let opened = Arc::new(AtomicUsize::new(0));
    let (pool, changes) = failing_pool(Arc::clone(&opened));
    let before = changes.version();
    let a = pool.acquire("CAM (1)", false, None, None).expect("lease");
    let b = pool.acquire("CAM (1)", false, None, None).expect("lease");
    assert_eq!(pool.counts().get("CAM (1)"), Some(&2));
    wait_for("the receiver to be tried once", || opened.load(Ordering::SeqCst) == 1);
    assert_eq!(opened.load(Ordering::SeqCst), 1, "a second listener shares the receiver");
    assert!(changes.version() > before, "acquiring is a change the page hears");
    // The refusal is written down after the opener returns, on its thread.
    wait_for("the refusal", || pool.error("CAM (1)") == "Could not receive that source.");
    a.release();
    a.release();
    assert_eq!(pool.counts().get("CAM (1)"), Some(&1), "releasing twice lets go once");
    drop(b);
    assert!(pool.counts().is_empty(), "the last listener closes the entry");
}

#[test]
fn the_low_bandwidth_receiver_is_its_own_entry_and_not_counted() {
    let opened = Arc::new(AtomicUsize::new(0));
    let (pool, _) = failing_pool(Arc::clone(&opened));
    let _hi = pool.acquire("S", false, None, None).expect("lease");
    let _lo = pool.acquire("S", true, None, None).expect("lease");
    wait_for("both receivers to be tried", || opened.load(Ordering::SeqCst) == 2);
    assert_eq!(pool.counts().get("S"), Some(&1));
    assert!(pool.acquire("", false, None, None).is_none(), "no source, no lease");
    assert!(pool.acquire_audio("", Arc::new(|_| {})).is_none(), "nor for sound");
}

/// A pool whose receivers stay "connecting" until the flag is set, noting what each asked for.
fn connecting_pool() -> (Arc<Pool>, Arc<std::sync::Mutex<Vec<Bandwidth>>>, Arc<AtomicBool>) {
    let asked = Arc::new(std::sync::Mutex::new(Vec::new()));
    let give_up = Arc::new(AtomicBool::new(false));
    let (a2, g2) = (Arc::clone(&asked), Arc::clone(&give_up));
    let pool = Pool::with_opener(Arc::default(), None, Arc::new(move |_, bandwidth| {
        a2.lock().expect("asked").push(bandwidth);
        wait_for("the test to end", || g2.load(Ordering::SeqCst));
        Err("no such source".to_owned())
    }));
    (pool, asked, give_up)
}

#[test]
fn sound_shares_a_picture_receiver_that_is_already_open() {
    for low in [false, true] {
        let (pool, asked, give_up) = connecting_pool();
        let picture = pool.acquire("S", low, None, None).expect("lease");
        let sound = pool.acquire_audio("S", Arc::new(|_| {})).expect("lease");
        let kind = if low { Bandwidth::Lowest } else { Bandwidth::Highest };
        assert_eq!(pool.receivers("S"), [kind]);
        assert_eq!(pool.counts().get("S"), (!low).then_some(&1), "someone who only listens is not counted");
        give_up.store(true, Ordering::SeqCst);
        drop((sound, picture));
        assert!(pool.receivers("S").is_empty());
        assert_eq!(*asked.lock().expect("asked"), [kind], "no second receiver was opened");
    }
}

#[test]
fn sound_alone_opens_an_audio_only_receiver() {
    let (pool, asked, give_up) = connecting_pool();
    let a = pool.acquire_audio("S", Arc::new(|_| {})).expect("lease");
    let b = pool.acquire_audio("S", Arc::new(|_| {})).expect("lease");
    assert_eq!(pool.receivers("S"), [Bandwidth::AudioOnly]);
    assert!(pool.counts().is_empty());
    give_up.store(true, Ordering::SeqCst);
    drop((a, b));
    assert!(pool.receivers("S").is_empty());
    assert_eq!(*asked.lock().expect("asked"), [Bandwidth::AudioOnly]);
}

/// Live sound is never moved to another connection.
#[test]
fn sound_stays_on_its_receiver_when_pictures_come_and_go() {
    let (pool, asked, give_up) = connecting_pool();
    let sound = pool.acquire_audio("S", Arc::new(|_| {})).expect("lease");
    let picture = pool.acquire("S", false, None, None).expect("lease");
    assert_eq!(pool.receivers("S"), [Bandwidth::Highest, Bandwidth::AudioOnly]);
    give_up.store(true, Ordering::SeqCst);
    picture.release();
    assert_eq!(pool.receivers("S"), [Bandwidth::AudioOnly]);
    drop(sound);
    assert!(pool.receivers("S").is_empty());
    assert_eq!(asked.lock().expect("asked").len(), 2);

    let (pool, asked, give_up) = connecting_pool();
    let picture = pool.acquire("S", false, None, None).expect("lease");
    let sound = pool.acquire_audio("S", Arc::new(|_| {})).expect("lease");
    picture.release();
    let more = pool.acquire_audio("S", Arc::new(|_| {})).expect("lease");
    assert_eq!(pool.receivers("S"), [Bandwidth::Highest], "the picture receiver stays while someone hears it");
    assert!(pool.counts().is_empty());
    give_up.store(true, Ordering::SeqCst);
    drop((sound, more));
    assert!(pool.receivers("S").is_empty());
    assert_eq!(*asked.lock().expect("asked"), [Bandwidth::Highest]);
}

#[test]
fn close_all_lets_go_of_everything() {
    let (pool, _) = failing_pool(Arc::new(AtomicUsize::new(0)));
    let lease = pool.acquire("S", false, None, None).expect("lease");
    pool.close_all();
    assert!(pool.counts().is_empty());
    lease.release();
}

/// Threads follow the sources held, never the number of acquires, and letting go ends them (issue 782).
#[test]
fn acquiring_many_times_does_not_grow_the_thread_count() {
    static STARTED: AtomicUsize = AtomicUsize::new(0);
    static ENDED: AtomicUsize = AtomicUsize::new(0);
    struct OnExit;
    impl Drop for OnExit {
        fn drop(&mut self) {
            ENDED.fetch_add(1, Ordering::SeqCst);
        }
    }
    // A thread-local is dropped when its thread ends, so this counts the receiver threads that have finished.
    thread_local!(static GUARD: std::cell::OnceCell<OnExit> = const { std::cell::OnceCell::new() });
    let pool = Pool::with_opener(Arc::default(), None, Arc::new(|_, _| {
        GUARD.with(|g| {
            g.get_or_init(|| OnExit);
        });
        STARTED.fetch_add(1, Ordering::SeqCst);
        Err("no such source".to_owned())
    }));
    let acquire = |n: usize| pool.acquire(&format!("CAM {n}"), false, None, None).expect("lease");
    let held: Vec<_> = (0..1000).map(|i| acquire(i % 4)).collect();
    wait_for("one thread per source", || STARTED.load(Ordering::SeqCst) == 4);
    drop(held);
    assert_eq!((STARTED.load(Ordering::SeqCst), ENDED.load(Ordering::SeqCst)), (4, 4), "the last lease joins its thread");
    for _ in 0..100 {
        drop(acquire(0));
        assert!(STARTED.load(Ordering::SeqCst) - ENDED.load(Ordering::SeqCst) == 0, "no thread outlives its lease");
    }
}

fn viewers(max: i64) -> (Viewers, Arc<Pool>) {
    let (pool, _) = failing_pool(Arc::new(AtomicUsize::new(0)));
    let limits = Limits::from_settings(&serde_json::json!({"view_max": max}));
    (Viewers::new(Arc::clone(&pool), Arc::new(move || limits)), pool)
}

#[test]
fn a_feed_is_shared_and_view_max_is_kept() {
    let (v, pool) = viewers(2);
    let a1 = v.open("A").expect("feed");
    let a2 = v.open("A").expect("same feed");
    assert!(Arc::ptr_eq(&a1, &a2));
    assert_eq!(a1.viewers(), 2);
    let _b = v.open("B").expect("second feed");
    assert!(v.open("C").is_none(), "view_max sources are already being watched");
    v.close(&a1);
    assert_eq!(pool.counts().get("A"), Some(&1), "one viewer is still watching");
    v.close(&a2);
    assert!(!pool.counts().contains_key("A"), "the last viewer gives the receiver back");
    assert!(v.open("C").is_some(), "a place is free again");
    v.close_all();
    assert!(pool.counts().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_browser_gets_frames_newer_than_the_one_it_has() {
    let (v, _) = viewers(4);
    let feed = v.open("A").expect("feed");
    assert!(feed.next(0, Duration::from_millis(50)).await.is_none(), "nothing arrives from a source that sends nothing");
    feed.publish(vec![1, 2, 3]);
    let (seq, framed) = feed.next(0, Duration::from_secs(1)).await.expect("a frame");
    assert_eq!((seq, &framed), (1, &part(&[1, 2, 3])));
    let again = feed.next(0, Duration::from_secs(1)).await.expect("a frame");
    assert_eq!(again.1.as_ptr(), framed.as_ptr(), "every browser shares one framed copy");
    let waiting = { let f = Arc::clone(&feed); tokio::spawn(async move { f.next(seq, Duration::from_secs(2)).await }) };
    tokio::time::sleep(Duration::from_millis(50)).await; // allow-sleep: lets the waiter start before the frame is published
    feed.publish(vec![9]);
    assert_eq!(waiting.await.expect("task"), Some((2, part(&[9]))));
    assert!(feed.next(2, Duration::from_millis(50)).await.is_none(), "the same frame is not sent twice");
}

/// A browser that stops reading stops asking for frames, and nothing is converted for it (issue 781).
#[tokio::test(flavor = "multi_thread")]
async fn a_picture_nobody_is_waiting_for_is_not_encoded() {
    let (v, _) = viewers(4);
    let feed = v.open("A").expect("feed");
    let limits = Limits::from_settings(&serde_json::json!({"view_fps": 60}));
    let frame = relay_ndi::recv::Video { width: 8, height: 4, fps: 30.0, fourcc: "BGRA", data: vec![90; 128].into(), timecode: 0, timestamp: 0, metadata: String::new() };
    feed.on_frame(&frame, limits);
    assert!(feed.next(0, Duration::from_millis(50)).await.is_none(), "the viewer was not reading, so the frame was not kept");
    let waiting = { let f = Arc::clone(&feed); tokio::spawn(async move { f.next(0, Duration::from_secs(5)).await }) };
    let end = std::time::Instant::now() + Duration::from_secs(5);
    while !waiting.is_finished() {
        assert!(std::time::Instant::now() < end, "timed out waiting for a frame");
        feed.on_frame(&frame, limits);
        tokio::time::sleep(Duration::from_millis(20)).await; // allow-sleep: polls until the waiter has subscribed
    }
    let (seq, framed) = waiting.await.expect("task").expect("a frame");
    assert_eq!(seq, 1);
    assert!(framed.windows(2).any(|w| w == [0xFF, 0xD8]), "the part holds a JPEG");
}

#[test]
fn a_part_is_framed_like_the_python_stream() {
    let p = part(&[0xFF, 0xD8, 0xFF, 0xD9]);
    let text = String::from_utf8_lossy(&p).into_owned();
    assert!(text.starts_with(&format!("--{BOUNDARY}\r\nContent-Type: image/jpeg\r\nContent-Length: 4\r\n\r\n")));
    assert!(p.ends_with(&[0xFF, 0xD9, b'\r', b'\n']));
}
