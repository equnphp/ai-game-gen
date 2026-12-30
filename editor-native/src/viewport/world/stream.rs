//! 每次试玩独占一个来源、一个后台线程和一个有界回访文件。
//! 驻留地块是优化，不影响存档身份或障碍判定；物理仍用同一份整数格轮廓。
use super::super::scene::DrawObject;
use super::{
    data::{Spec, View},
    footprint::{self, Footprint},
    land,
    sim::{self, Cell, Point, SIDE},
    terrain,
};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, VecDeque},
    fs::{File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
    },
};

const STRIDE: usize = SIDE as usize + 1;
const POINTS: usize = STRIDE * STRIDE;
const SAMPLE_BYTES: usize = 6 * 4;
const PAGE_BYTES: usize = POINTS * SAMPLE_BYTES;
const SLOTS: usize = 96;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Ground {
    pub h: f32,
    pub normal: [f32; 3],
    pub tint: [f32; 2],
    pub shape: Option<Footprint>,
}
impl Ground {
    pub fn sample(w: &Spec, (x, z): Cell) -> Self {
        let (a, b) = (x as f32, z as f32);
        let [f, g, _] = terrain::scatter(w.seed, x, z, 2);
        Self {
            h: terrain::height(w.seed, a, b),
            normal: if w.view == View::Flat {
                [0., 1., 0.]
            } else {
                terrain::normal(w.seed, a, b)
            },
            tint: [f, g],
            shape: footprint::at(w, (x, z)),
        }
    }
}

// 边界多采一行一列顶点。碰撞/地物归属仍为左闭右开，不创建重复实例。
pub(super) struct Grid {
    origin: Cell,
    points: Box<[Ground]>,
}
impl Grid {
    fn build(w: &Spec, k: Cell, bytes: Option<&[u8]>) -> Self {
        let origin = (k.0 * SIDE, k.1 * SIDE);
        let points = (0..POINTS)
            .map(|index| {
                let c = (
                    origin.0 + (index % STRIDE) as i32,
                    origin.1 + (index / STRIDE) as i32,
                );
                if let Some(raw) = bytes {
                    let mut floats = raw[index * SAMPLE_BYTES..]
                        .chunks_exact(4)
                        .map(|b| f32::from_le_bytes(b.try_into().unwrap()));
                    Ground {
                        h: floats.next().unwrap(),
                        normal: std::array::from_fn(|_| floats.next().unwrap()),
                        tint: std::array::from_fn(|_| floats.next().unwrap()),
                        // 文件只缓存基础顶点与材质，实体必须由当前运行的规则重新解析。
                        shape: footprint::at(w, c),
                    }
                } else {
                    Ground::sample(w, c)
                }
            })
            .collect();
        Self { origin, points }
    }
    pub fn at(&self, (x, z): Cell) -> Ground {
        self.points[(z - self.origin.1) as usize * STRIDE + (x - self.origin.0) as usize]
    }
    fn bytes(&self) -> Vec<u8> {
        let mut data = Vec::with_capacity(PAGE_BYTES);
        for g in &self.points {
            for v in std::iter::once(g.h).chain(g.normal).chain(g.tint) {
                data.extend(v.to_le_bytes());
            }
        }
        data
    }
}

pub(super) struct Page {
    pub grid: Arc<Grid>,
    pub objects: Vec<DrawObject>,
}
impl Page {
    fn assemble(w: &Spec, k: Cell, grid: Grid) -> Self {
        let objects = if w.view == View::Flat {
            Vec::new()
        } else {
            land::batches(w, k, &grid)
        };
        Self {
            grid: Arc::new(grid),
            objects,
        }
    }
    pub fn generate(w: &Spec, k: Cell) -> Self {
        Self::assemble(w, k, Grid::build(w, k, None))
    }
}

// 文件先独占创建再解除名字，进程被系统回收也不留下旧缓存。只在后台做 I/O。
// 固定 96 × 6936 字节，不把写盘成功作为进入世界或存档的条件。
struct Store {
    file: File,
    next: usize,
    index: BTreeMap<Cell, (usize, [u8; 32])>,
}
impl Store {
    fn open(root: &Path) -> Option<Self> {
        // 临时文件只允许位于宿主提供的真实目录，禁用时直接走内存生成。
        if !root.is_absolute() || root.is_symlink() || !root.is_dir() {
            return None;
        }
        let path = root.join(format!(".region-{}.tmp", uuid::Uuid::new_v4()));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .ok()?;
        if std::fs::remove_file(&path).is_err() {
            drop(file);
            let _ = std::fs::remove_file(path);
            return None;
        }
        Some(Self {
            file,
            next: 0,
            index: Default::default(),
        })
    }
    fn put(&mut self, k: Cell, grid: &Grid) -> std::io::Result<()> {
        let slot = self.next;
        self.index.retain(|&old, (idx, _)| old != k && *idx != slot);
        let bytes = grid.bytes();
        self.file
            .seek(SeekFrom::Start((slot * PAGE_BYTES) as u64))?;
        self.file.write_all(&bytes)?;
        self.index.insert(k, (slot, Sha256::digest(&bytes).into()));
        self.next = (slot + 1) % SLOTS;
        Ok(())
    }
    fn get(&mut self, w: &Spec, k: Cell) -> Option<Grid> {
        let &(slot, hash) = self.index.get(&k)?;
        self.file
            .seek(SeekFrom::Start((slot * PAGE_BYTES) as u64))
            .ok()?;
        let mut bytes = vec![0; PAGE_BYTES];
        self.file.read_exact(&mut bytes).ok()?;
        if <[u8; 32]>::from(Sha256::digest(&bytes)) != hash {
            self.index.remove(&k);
            return None;
        }
        Some(Grid::build(w, k, Some(&bytes)))
    }
}

// 只在靠近边缘的 5 米内预备下一列/行。过角时两条可能路径共用最多 11 个候选块。
fn forecast(at: Point) -> (Cell, Cell) {
    let center = sim::chunk(at);
    let axis = |x: f32| {
        let f = x.rem_euclid(SIDE as f32);
        if f < 5. {
            -1
        } else if f > SIDE as f32 - 5. {
            1
        } else {
            0
        }
    };
    (center, (axis(at[0]), axis(at[1])))
}
// 只读已经完整验证的 A* 结果，最多查看前两个区宽的路点。
// 过界前可提前加载拐弯方向，不按整条路径分配资源，也不改变路线或存档。
fn along_route(at: Point, route: &VecDeque<Cell>) -> (Cell, Cell) {
    if route.is_empty() {
        return forecast(at);
    }
    let center = sim::chunk(at);
    let mut dx = 0;
    let mut dz = 0;
    for &(x, z) in route.iter().take(2 * SIDE as usize) {
        if dx == 0 {
            dx = (x.div_euclid(SIDE) - center.0).signum();
        }
        if dz == 0 {
            dz = (z.div_euclid(SIDE) - center.1).signum();
        }
        if dx != 0 && dz != 0 {
            break;
        }
    }
    (center, (dx, dz))
}
pub(super) fn inside(w: &Spec, (x, z): Cell) -> bool {
    x * SIDE <= w.bound()
        && z * SIDE <= w.bound()
        && (x + 1) * SIDE > -w.bound()
        && (z + 1) * SIDE > -w.bound()
}
fn upcoming(w: &Spec, ((a, b), (dx, dz)): (Cell, Cell)) -> Vec<Cell> {
    let mut todo = Vec::with_capacity(11);
    for x in a - 2 + dx.min(0)..=a + 2 + dx.max(0) {
        for z in b - 2 + dz.min(0)..=b + 2 + dz.max(0) {
            if ((x - a).abs() > 2 || (z - b).abs() > 2) && inside(w, (x, z)) {
                todo.push((x, z));
            }
        }
    }
    todo
}

struct Request {
    serial: u64,
    todo: Vec<Cell>,
    retired: Vec<(Cell, Arc<Grid>)>,
}
struct Reply {
    serial: u64,
    cell: Cell,
    page: Page,
}
pub(super) struct Stream {
    serial: Arc<AtomicU64>,
    request: SyncSender<Request>,
    replies: Receiver<Reply>,
    forecast: Option<(Cell, Cell)>,
    ready: BTreeMap<Cell, Page>,
    // 队列满时只保留最后一次预取意图。离开过快就由同步路径安全补齐。
    deferred: Option<Request>,
}
impl Stream {
    pub fn new(w: &Spec, root: &Path) -> Option<Self> {
        let (request, jobs) = mpsc::sync_channel::<Request>(1);
        let (send, replies) = mpsc::sync_channel(2);
        let serial = Arc::new(AtomicU64::new(0));
        let current = Arc::clone(&serial);
        let w = w.clone();
        let root = root.to_owned();
        // 闭包持有本次不可变配方及独占通道；切世界时不能把旧结果投给新会话。
        std::thread::Builder::new()
            .name("gg-region".into())
            .spawn(move || {
                let mut cache = Store::open(&root);
                while let Ok(req) = jobs.recv() {
                    for (k, grid) in req.retired {
                        if current.load(Ordering::Acquire) != req.serial {
                            break;
                        }
                        let Some(store) = cache.as_mut() else { break };
                        if store.put(k, &grid).is_err() {
                            // 存储空间不足时本次试玩不再反复写盘。
                            cache = None;
                            break;
                        }
                    }
                    for cell in req.todo {
                        if current.load(Ordering::Acquire) != req.serial {
                            break;
                        }
                        let grid = cache
                            .as_mut()
                            .and_then(|c| c.get(&w, cell))
                            .unwrap_or_else(|| Grid::build(&w, cell, None));
                        let page = Page::assemble(&w, cell, grid);
                        if current.load(Ordering::Acquire) != req.serial {
                            break;
                        }
                        if send
                            .send(Reply {
                                serial: req.serial,
                                cell,
                                page,
                            })
                            .is_err()
                        {
                            return;
                        }
                    }
                }
            })
            .ok()?;
        Some(Self {
            serial,
            request,
            replies,
            forecast: None,
            ready: Default::default(),
            deferred: None,
        })
    }
    pub fn poll(&mut self) {
        for _ in 0..2 {
            let Ok(reply) = self.replies.try_recv() else {
                break;
            };
            self.accept(reply);
        }
    }
    fn accept(&mut self, reply: Reply) {
        if reply.serial == self.serial.load(Ordering::Acquire) {
            self.ready.insert(reply.cell, reply.page);
        }
    }
    pub fn take(&mut self, k: Cell) -> Option<Page> {
        self.ready.remove(&k)
    }
    pub fn suspend(&mut self) {
        // 切入后台只保留当前可见地块。旧任务即使已经在发送结果也不能覆盖恢复后的窗口。
        self.serial.fetch_add(1, Ordering::AcqRel);
        self.forecast = None;
        self.deferred = None;
        self.ready.clear();
        while self.replies.try_recv().is_ok() {}
    }
    pub fn request(
        &mut self,
        w: &Spec,
        at: Point,
        route: &VecDeque<Cell>,
        retired: Vec<(Cell, Arc<Grid>)>,
    ) {
        let next = along_route(at, route);
        if self.forecast != Some(next) {
            self.forecast = Some(next);
            let serial = self.serial.fetch_add(1, Ordering::AcqRel) + 1;
            let mut todo = upcoming(w, next);
            self.ready.retain(|k, _| todo.contains(k));
            todo.retain(|k| !self.ready.contains_key(k));
            self.deferred = Some(Request {
                serial,
                todo,
                retired,
            });
        }
        if let Some(req) = self.deferred.take() {
            if let Err(mpsc::TrySendError::Full(req)) = self.request.try_send(req) {
                self.deferred = Some(req);
            }
        }
    }
}
impl Drop for Stream {
    fn drop(&mut self) {
        self.serial.fetch_add(1, Ordering::AcqRel);
        // 接收端随实例销毁，正在等待投递的后台线程也能结束。
    }
}

#[cfg(test)]
mod tests {
    use super::super::data::fixture;
    use super::*;

    #[test]
    fn signed_forecast_is_clipped_and_tightly_bounded() {
        let mut w = fixture();
        w.radius = 512;
        for (at, expected) in [
            ([8., 8.], 0usize),
            ([15., 8.], 5),
            ([-0.05, 0.], 11),
            ([511., 511.], 0),
            ([-511., -511.], 0),
        ] {
            let (center, dir) = forecast(at);
            let next = upcoming(&w, (center, dir));
            assert_eq!(next.len(), expected, "{at:?}");
            for k in &next {
                assert!(inside(&w, *k));
                assert!((k.0 - center.0).abs() > 2 || (k.1 - center.1).abs() > 2);
            }
        }
    }

    #[test]
    fn planned_turns_preload_before_manual_threshold() {
        let mut w = fixture();
        w.radius = 512;
        let route: VecDeque<_> = (9..=19)
            .map(|x| (x, -8))
            .chain((-7..=1).map(|z| (19, z)))
            .collect();
        assert_eq!(forecast([8., -8.]), ((0, -1), (0, 0)));
        let planned = along_route([8., -8.], &route);
        assert_eq!(planned, ((0, -1), (1, 1)));
        let cells = upcoming(&w, planned);
        assert_eq!(cells.len(), 11);
        assert!(cells.contains(&(3, 2)));
        assert!(Store::open(Path::new(".")).is_none());
    }

    #[test]
    fn file_is_bounded_exact_and_never_supplies_corrupt_vertices() {
        let mut w = fixture();
        w.radius = 512;
        let mut store = Store::open(&std::env::temp_dir()).unwrap();
        let k = (-1, 0);
        let original = Grid::build(&w, k, None);
        store.put(k, &original).unwrap();
        let from_file = store.get(&w, k).unwrap();
        assert_eq!(original.points, from_file.points);
        assert_eq!(
            Page::assemble(&w, k, original)
                .objects
                .iter()
                .map(|o| o.shape.clone())
                .collect::<Vec<_>>(),
            Page::assemble(&w, k, from_file)
                .objects
                .iter()
                .map(|o| o.shape.clone())
                .collect::<Vec<_>>()
        );
        store.file.seek(SeekFrom::Start(0)).unwrap();
        store.file.write_all(&[0xff; 8]).unwrap();
        assert!(store.get(&w, k).is_none());
        for i in 0..=SLOTS {
            let a = ((i % 16) as i32, (i / 16) as i32);
            store.put(a, &Grid::build(&w, a, None)).unwrap();
        }
        assert_eq!(store.index.len(), SLOTS);
        assert!(store.get(&w, (0, 0)).is_none());
        assert_eq!(
            store.file.metadata().unwrap().len(),
            (PAGE_BYTES * SLOTS) as u64
        );
    }

    #[test]
    fn a_delayed_request_cannot_overwrite_a_new_forecast() {
        let mut w = fixture();
        w.view = View::Flat;
        let mut worker = Stream::new(&w, &std::env::temp_dir()).unwrap();
        worker.request(&w, [15., 8.], &VecDeque::new(), vec![]);
        let late = worker
            .replies
            .recv_timeout(std::time::Duration::from_secs(8))
            .unwrap();
        assert_eq!(late.cell, (3, -2));
        worker.request(&w, [-15., 8.], &VecDeque::new(), vec![]);
        worker.accept(late);
        assert!(worker.ready.is_empty());
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(8);
        while worker.ready.len() < 5 {
            let reply = worker
                .replies
                .recv_timeout(deadline.saturating_duration_since(std::time::Instant::now()))
                .unwrap();
            worker.accept(reply);
        }
        assert!(worker.ready.keys().all(|k| k.0 == -4));
        let page = worker.take((-4, 0)).unwrap();
        assert_eq!(page.grid.at((-63, 2)), Ground::sample(&w, (-63, 2)));
        let serial = worker.serial.load(Ordering::Acquire);
        worker.suspend();
        worker.accept(Reply {
            serial,
            cell: (-4, 0),
            page,
        });
        assert!(worker.ready.is_empty());
        assert!(worker.forecast.is_none() && worker.deferred.is_none());
    }
}
