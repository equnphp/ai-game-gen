//! 用与正常入口相同的有界通道控制出队与回包顺序，不靠 sleep 猜后台线程进度。
use super::super::data::fixture;
use super::*;

fn held() -> (Stream, Receiver<Request>, SyncSender<Reply>) {
    let (request, jobs) = mpsc::sync_channel(1);
    let (send, replies) = mpsc::sync_channel(2);
    let stream = Stream::connected(
        Arc::new(AtomicU64::new(0)),
        Arc::new(AtomicU64::new(0)),
        request,
        replies,
    );
    (stream, jobs, send)
}

fn reply(w: &Spec, req: &Request) -> Reply {
    let cell = req.loads[0].cell;
    assert!(req.loads[0].detail.is_none());
    Reply {
        serial: req.serial,
        cell,
        page: Built::Base(Page::generate(w, cell)),
    }
}

#[test]
fn stalled_queue_drops_the_unsent_grids_and_resumes_only_the_latest_direction() {
    let mut w = fixture();
    w.view = View::Flat;
    let (mut stream, jobs, send) = held();
    let empty = BTreeMap::new();
    let at = [8., 8.];
    let east = VecDeque::from([(16, 8)]);
    let south = VecDeque::from([(8, 16)]);
    let west = VecDeque::from([(-1, 8)]);
    let north = VecDeque::from([(8, -1)]);
    stream.request(&w, at, &east, &empty, vec![]);
    let running = jobs.try_recv().unwrap();
    stream.request(&w, at, &south, &empty, vec![]);
    // 一批正在构造，另一批仍在单槽队列。第三批的回写引用只能由 deferred 持有。
    let retired = Arc::new(Grid::build(&w, (-3, 0), None));
    let weak = Arc::downgrade(&retired);
    stream.request(&w, at, &west, &empty, vec![((-3, 0), retired)]);
    assert!(stream.deferred.is_some() && weak.upgrade().is_some());
    for _ in 0..MAX_STALLED_FRAMES {
        stream.poll_frame(false);
        stream.poll();
    }
    assert!(stream.congested());
    for _ in 1..MAX_STALLED_FRAMES {
        stream.poll_frame(true);
        assert!(stream.congested());
    }
    // 旧代回复不能延长当前代的等待时间。
    assert!(send.try_send(reply(&w, &running)).is_ok());
    stream.poll_frame(true);
    assert!(stream.worker == Worker::Draining);
    assert!(stream.ready.is_empty() && stream.deferred.is_none());
    assert!(!stream.congested() && weak.upgrade().is_none());

    let queued = jobs.try_recv().unwrap();
    stream.finished.store(running.serial, Ordering::Release);
    for route in [&east, &west, &north].into_iter().cycle().take(3000) {
        stream.poll_frame(true);
        stream.request(&w, at, route, &empty, vec![]);
        assert!(stream.worker == Worker::Draining);
        assert!(jobs.try_recv().is_err() && !stream.congested());
        stream.assert_resident_limits();
    }
    // 必须等最后实际入队的南向批次退出。仅在主线程暂存过的西向批次永远不会有回执。
    assert!(send.try_send(reply(&w, &queued)).is_ok());
    stream.finished.store(queued.serial, Ordering::Release);
    stream.poll_frame(true);
    stream.request(&w, at, &north, &empty, vec![]);
    let fresh = jobs.try_recv().unwrap();
    assert!(stream.worker == Worker::Running);
    assert!(fresh.serial > queued.serial);
    assert_eq!(fresh.loads.len(), 5);
    assert!(fresh.loads.iter().all(|l| l.cell.1 == -3));
    assert!(stream.ready.is_empty());
    assert!(send.try_send(reply(&w, &fresh)).is_ok());
    stream.poll_frame(true);
    assert_eq!(stream.pending, 4);
    assert_eq!(stream.ready.len(), 1);
    stream.assert_resident_limits();
}

#[test]
fn useful_progress_restarts_the_deadline_and_static_tier_change_keeps_its_page() {
    let w = fixture();
    let (mut stream, jobs, send) = held();
    let empty = BTreeMap::new();
    let route = VecDeque::new();
    stream.request(&w, [8., 8.], &route, &empty, vec![]);
    stream.request(&w, [15., 8.], &route, &empty, vec![]);
    let east = jobs.try_recv().unwrap();
    let cell = east.loads[0].cell;
    for _ in 1..MAX_STALLED_FRAMES {
        stream.poll_frame(true);
    }
    assert!(send.try_send(reply(&w, &east)).is_ok());
    stream.poll_frame(true);
    let keep = Arc::clone(&stream.ready[&cell].grid);
    stream.detail_policy(false);
    stream.request(&w, [15., 8.], &route, &empty, vec![]);
    let rest = jobs.try_recv().unwrap();
    assert_eq!(rest.loads.len(), 4);
    assert!(rest.loads.iter().all(|job| job.cell != cell));
    for _ in 1..MAX_STALLED_FRAMES {
        stream.poll_frame(true);
        assert!(stream.worker == Worker::Running);
    }
    stream.poll_frame(true);
    assert!(stream.worker == Worker::Draining);
    assert!(Arc::ptr_eq(&keep, &stream.take(cell).unwrap().grid));
    stream.suspend();
    drop(send);
    stream.poll_frame(true);
    assert!(stream.worker == Worker::Closed);
    stream.request(&w, [15., 8.], &VecDeque::from([(16, 8)]), &empty, vec![]);
    assert!(jobs.try_recv().is_err() && !stream.congested());
}

#[test]
fn writeback_only_backlog_does_not_downgrade_presentation() {
    let w = fixture();
    let (mut stream, _jobs, _send) = held();
    for x in [8., 24.] {
        let k = (-3, 0);
        let grid = Arc::new(Grid::build(&w, k, None));
        stream.request(
            &w,
            [x, 8.],
            &VecDeque::new(),
            &BTreeMap::new(),
            vec![(k, grid)],
        );
    }
    assert!(stream.deferred.is_some() && !stream.congested());
    for _ in 0..MAX_STALLED_FRAMES {
        stream.poll_frame(true);
    }
    assert!(stream.deferred.is_none() && !stream.congested());
}

#[test]
fn repeated_edge_jitter_preserves_the_batch_but_a_slow_turn_releases_it() {
    let mut w = fixture();
    w.view = View::Flat;
    let empty = BTreeMap::new();
    let route = VecDeque::new();
    for sign in [-1., 1.] {
        let (mut stream, jobs, _send) = held();
        let point = |x: f32| [x * sign, 8.];
        stream.request(&w, point(8.), &route, &empty, vec![]);
        stream.request(&w, point(11.04), &route, &empty, vec![]);
        let original = jobs.try_recv().unwrap();
        for x in [10.96, 11.04].into_iter().cycle().take(4096) {
            stream.request(&w, point(x), &route, &empty, vec![]);
            assert_eq!(stream.serial.load(Ordering::Acquire), original.serial);
        }
        for x in [14., 13.9, 13.8] {
            stream.request(&w, point(x), &route, &empty, vec![]);
            assert_eq!(stream.serial.load(Ordering::Acquire), original.serial);
        }
        stream.request(&w, point(13.7), &route, &empty, vec![]);
        assert_eq!(stream.forecast.unwrap().1, (0, 0));
        assert!(jobs.try_recv().is_err() && !stream.congested());
        // A* 直接接管，跳过手动方向的回摆保护。
        let planned = VecDeque::from([((13. * sign) as i32, 16)]);
        stream.request(&w, point(13.7), &planned, &empty, vec![]);
        let south = jobs.try_recv().unwrap();
        assert_eq!(south.loads.len(), 5);
        assert!(south.loads.iter().all(|l| l.cell.1 == 3));
    }
}

#[test]
fn truncated_cache_page_is_rewritten_in_place_without_evicting_a_good_page() {
    let w = fixture();
    let mut store = Store::open(&std::env::temp_dir()).unwrap();
    let a = Grid::build(&w, (-1, 0), None);
    let b = Grid::build(&w, (0, 0), None);
    store.put((-1, 0), &a).unwrap();
    store.put((0, 0), &b).unwrap();
    store.file.set_len((2 * PAGE_BYTES - 1) as u64).unwrap();
    assert!(store.get(&w, (0, 0)).is_none());
    assert!(!store.index.contains_key(&(0, 0)));
    assert_eq!(store.recent, VecDeque::from([(-1, 0)]));
    store.put((0, 0), &b).unwrap();
    assert_eq!(
        store.file.metadata().unwrap().len(),
        (2 * PAGE_BYTES) as u64
    );
    assert_eq!(store.get(&w, (-1, 0)).unwrap().points, a.points);
    assert_eq!(store.get(&w, (0, 0)).unwrap().points, b.points);
}
