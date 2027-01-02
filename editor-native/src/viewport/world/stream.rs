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
// 只累计前台有效表现帧。正常满批最多 18 层，每次收取当前代的一层就重新计数。
const MAX_STALLED_FRAMES: u8 = 24;
const LOOKAHEAD: f32 = 5.;
const RETREAT: f32 = 0.25;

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
    // 装饰物在格内直接读驻留顶点。只有光斑跨块时才按同一配方求邻块高度。
    pub fn height(&self, w: &Spec, x: f32, z: f32) -> f32 {
        let (a, b) = (x.floor() as i32, z.floor() as i32);
        if a < self.origin.0
            || b < self.origin.1
            || a >= self.origin.0 + SIDE
            || b >= self.origin.1 + SIDE
        {
            return land::y(w, x, z);
        }
        let (u, v) = (x - a as f32, z - b as f32);
        let h = |i, j| self.at((a + i, b + j)).h;
        if u + v <= 1. {
            h(0, 0) * (1. - u - v) + h(1, 0) * u + h(0, 1) * v
        } else {
            h(1, 1) * (u + v - 1.) + h(1, 0) * (1. - v) + h(0, 1) * (1. - u)
        }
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
    pub near: Option<Vec<DrawObject>>,
}
impl Page {
    fn assemble(w: &Spec, k: Cell, grid: Grid) -> Self {
        let objects = if w.view == View::Flat {
            Vec::new()
        } else {
            super::detail::base(w, k, &grid)
        };
        Self {
            grid: Arc::new(grid),
            objects,
            near: None,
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
    // 只在后台线程维护热度。反复跨区的热页不应被单向巡游的冷页挤掉。
    recent: VecDeque<Cell>,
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
            recent: VecDeque::with_capacity(SLOTS),
            index: Default::default(),
        })
    }
    fn put(&mut self, k: Cell, grid: &Grid) -> std::io::Result<()> {
        // 同一试玩代的地形配方不可变，折返卸载不重复写盘。再次读取仍核验文件内容。
        if self.index.contains_key(&k) {
            self.touch(k);
            return Ok(());
        }
        let slot = if self.index.len() == SLOTS {
            let cold = self.recent.pop_front().expect("满缓存必须有最早访问项");
            self.index.remove(&cold).unwrap().0
        } else {
            // 损坏页可能在任意槽，不能用索引长度覆盖仍存活的页。
            let mut occupied = [false; SLOTS];
            for &(i, _) in self.index.values() { occupied[i] = true; }
            occupied.iter().position(|v| !*v).unwrap()
        };
        let bytes = grid.bytes();
        self.file
            .seek(SeekFrom::Start((slot * PAGE_BYTES) as u64))?;
        self.file.write_all(&bytes)?;
        self.index.insert(k, (slot, Sha256::digest(&bytes).into()));
        self.recent.push_back(k);
        Ok(())
    }
    fn touch(&mut self, k: Cell) {
        self.recent.retain(|&old| old != k);
        self.recent.push_back(k);
    }
    fn get(&mut self, w: &Spec, k: Cell) -> Option<Grid> {
        let &(slot, hash) = self.index.get(&k)?;
        let mut bytes = vec![0; PAGE_BYTES];
        // 短读也须撤销索引；否则下次 put 会把无法读回的槽误当作热点，永远跳过回写。
        let read = self.file
            .seek(SeekFrom::Start((slot * PAGE_BYTES) as u64))
            .and_then(|_| self.file.read_exact(&mut bytes));
        if read.is_err() || <[u8; 32]>::from(Sha256::digest(&bytes)) != hash {
            self.index.remove(&k);
            self.recent.retain(|&old| old != k);
            return None;
        }
        self.touch(k);
        Some(Grid::build(w, k, Some(&bytes)))
    }
}

// 只在靠近边缘的 5 米内预备下一列/行。过角时两条可能路径共用最多 11 个候选块。
fn forecast(at: Point) -> (Cell, Cell) {
    let center = sim::chunk(at);
    let axis = |x: f32| {
        let f = x.rem_euclid(SIDE as f32);
        if f < LOOKAHEAD {
            -1
        } else if f > SIDE as f32 - LOOKAHEAD {
            1
        } else {
            0
        }
    };
    (center, (axis(at[0]), axis(at[1])))
}
// 鼠标或摇杆在预取分界线两侧小幅回摆时沿用在途队列。以最接近边缘的位置为准，
// 不把缓慢持续后退误判为一连串微抖。只有已排队方向才享有额外的四分之一米余量。
fn manual_axis(now: f32, prev: f32, want: i32, queued: i32, peak: &mut f32) -> i32 {
    if queued != 0 {
        let offset = now.rem_euclid(SIDE as f32);
        let distance = if queued > 0 { SIDE as f32 - offset } else { offset };
        let advance = (now - *peak) * queued as f32;
        if distance <= LOOKAHEAD + RETREAT && advance >= -RETREAT {
            if advance > 0. {
                *peak = now;
            }
            return queued;
        }
    }
    *peak = now;
    if (now - prev) * want as f32 > 0. { want } else { 0 }
}
// 只读已经完整验证的 A* 结果，最多查看前两个区宽的路点。
// 过界前可提前加载拐弯方向，不按整条路径分配资源，也不改变路线或存档。
fn along_route(at: Point, route: &VecDeque<Cell>) -> ((Cell, Cell), Option<Cell>) {
    if route.is_empty() {
        return (forecast(at), None);
    }
    let center = sim::chunk(at);
    let mut dx = 0;
    let mut dz = 0;
    let mut first = None;
    for &(x, z) in route.iter().take(2 * SIDE as usize) {
        let k = (x.div_euclid(SIDE), z.div_euclid(SIDE));
        if k != center && first.is_none() {
            first = Some(k);
        }
        if dx == 0 {
            dx = (k.0 - center.0).signum();
        }
        if dz == 0 {
            dz = (k.1 - center.1).signum();
        }
        if dx != 0 && dz != 0 {
            break;
        }
    }
    ((center, (dx, dz)), first)
}
// 手动斜向移动没有 A* 路点。比较两轴到分界线的剩余步数，先交付最早
// 缺失的一边。相差不足一步时保留原先顺序，避免摇杆微抖反复撤销队列。
fn first_seam(at: Point, prev: Point, ((x, z), (dx, dz)): (Cell, Cell), old: Option<Cell>) -> Option<Cell> {
    let east = (x + dx, z);
    let south = (x, z + dz);
    match (dx, dz) {
        (0, 0) => return None,
        (_, 0) => return Some(east),
        (0, _) => return Some(south),
        _ => {}
    }
    let steps = |i: usize, tile: i32, dir: i32| {
        let speed = (at[i] - prev[i]) * dir as f32;
        if speed <= 0. { return f32::INFINITY; }
        let edge = (tile + i32::from(dir > 0)) * SIDE;
        (edge as f32 - at[i]).abs() / speed
    };
    let a = steps(0, x, dx);
    let b = steps(1, z, dz);
    if a + 1. < b {
        Some(east)
    } else if b + 1. < a {
        Some(south)
    } else {
        // 同时跨两条边且没有既定顺序时，两翼同等紧急，沿用原来的近景优先队列。
        old.filter(|k| *k == east || *k == south)
    }
}

pub(super) fn inside(w: &Spec, (x, z): Cell) -> bool {
    x * SIDE <= w.bound()
        && z * SIDE <= w.bound()
        && (x + 1) * SIDE > -w.bound()
        && (z + 1) * SIDE > -w.bound()
}
fn upcoming(w: &Spec, plan: (Cell, Cell)) -> Vec<Cell> {
    strip(w, plan, 2)
}

// 沿相同方向预调入外圈基础块和内圈细节。斜穿角点时两者上限分别为 11 和 7。
fn strip(w: &Spec, ((a, b), (dx, dz)): (Cell, Cell), radius: i32) -> Vec<Cell> {
    let mut todo = Vec::with_capacity((4 * radius + 3) as usize);
    for x in a - radius + dx.min(0)..=a + radius + dx.max(0) {
        for z in b - radius + dz.min(0)..=b + radius + dz.max(0) {
            if ((x - a).abs() > radius || (z - b).abs() > radius) && inside(w, (x, z)) {
                todo.push((x, z));
            }
        }
    }
    todo
}

// 折返页和下一方向的预取共用 11 个基础槽、7 个近景槽。只复用不可变的网格，
// 不携带收集物、队友、碰撞激活或任务状态。离开相邻块或切后台即释放。
#[derive(Default)]
pub(super) struct Revisit {
    pub bases: BTreeMap<Cell, Page>,
    pub details: BTreeMap<Cell, Vec<DrawObject>>,
}

impl Revisit {
    // 已经预订给前进方向的槽位不能被折返页挤占。若方向反转，原页直接抵扣构建任务。
    fn reserve<T>(cache: &mut BTreeMap<Cell, T>, desired: &[Cell], capacity: usize) {
        let mut spare = capacity.saturating_sub(desired.len());
        cache.retain(|k, _| {
            if desired.contains(k) {
                true
            } else if spare > 0 {
                spare -= 1;
                true
            } else {
                false
            }
        });
    }
}

enum Built {
    Base(Page),
    Near(Vec<DrawObject>),
}
struct Load {
    cell: Cell,
    // 已驻留的基础格提升近景时直接传入只读采样；基础块才需要读盘或生成。
    detail: Option<Arc<Grid>>,
}
impl Load {
    fn priority(&self, first: Cell, after_turn: Cell) -> (u8, bool, i32) {
        let detail = self.detail.is_some();
        let radius = if detail { 1 } else { 2 };
        let in_ring = |(x, z): Cell| (self.cell.0 - x).abs().max((self.cell.1 - z).abs()) <= radius;
        let (when, center) = if in_ring(first) {
            (0, first)
        } else if in_ring(after_turn) {
            (1, after_turn)
        } else {
            (2, after_turn)
        };
        (
            when,
            detail,
            (self.cell.0 - center.0).abs() + (self.cell.1 - center.1).abs(),
        )
    }
}

struct Request {
    serial: u64,
    loads: Vec<Load>,
    retired: Vec<(Cell, Arc<Grid>)>,
}
struct Reply {
    serial: u64,
    cell: Cell,
    page: Built,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Worker {
    Running,
    Draining,
    Closed,
}
pub(super) struct Stream {
    serial: Arc<AtomicU64>,
    // 已投递的最后一代与工作线程真正处理完的代次分开，未入队的意图不能当作恢复凭据。
    submitted: u64,
    finished: Arc<AtomicU64>,
    worker: Worker,
    stalled_frames: u8,
    replan: bool,
    request: SyncSender<Request>,
    replies: Receiver<Reply>,
    forecast: Option<(Cell, Cell)>,
    crossing: Option<Cell>,
    previous: Option<Point>,
    manual_peak: Option<Point>,
    ready: BTreeMap<Cell, Page>,
    near: BTreeMap<Cell, Vec<DrawObject>>,
    // 队列满时只保留最后一次预取意图。离开过快就由同步路径安全补齐。
    deferred: Option<Request>,
    // 只计算本代已提交或待提交、尚未回收的构造任务，不把已取消的旧代算作压力。
    pending: usize,
    prefetch_near: bool,
    pub revisit: Revisit,
}
impl Stream {
    pub fn new(w: &Spec, root: &Path) -> Option<Self> {
        let (request, jobs) = mpsc::sync_channel::<Request>(1);
        let (send, replies) = mpsc::sync_channel(2);
        let serial = Arc::new(AtomicU64::new(0));
        let current = Arc::clone(&serial);
        let finished = Arc::new(AtomicU64::new(0));
        let completed = Arc::clone(&finished);
        let w = w.clone();
        let root = root.to_owned();
        // 闭包持有本次不可变配方及独占通道；切世界时不能把旧结果投给新会话。
        std::thread::Builder::new()
            .name("gg-region".into())
            .spawn(move || {
                let mut cache = Store::open(&root);
                while let Ok(req) = jobs.recv() {
                    // 按实际路径顺序供给地块。磁盘回写是可丢弃的优化，不能排在跨区首屏前面。
                    for Load { cell, detail } in req.loads {
                        if current.load(Ordering::Acquire) != req.serial {
                            break;
                        }
                        let page = match detail {
                            Some(grid) => Built::Near(super::detail::near(&w, cell, &grid)),
                            None => {
                                let grid = cache
                                    .as_mut()
                                    .and_then(|c| c.get(&w, cell))
                                    .unwrap_or_else(|| Grid::build(&w, cell, None));
                                Built::Base(Page::assemble(&w, cell, grid))
                            }
                        };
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
                    // 取消掉的批次也要回报已出队，投递与磁盘回写均结束后主线程才可恢复。
                    completed.store(req.serial, Ordering::Release);
                }
            })
            .ok()?;
        Some(Self::connected(serial, finished, request, replies))
    }
    fn connected(
        serial: Arc<AtomicU64>,
        finished: Arc<AtomicU64>,
        request: SyncSender<Request>,
        replies: Receiver<Reply>,
    ) -> Self {
        Self {
            serial,
            submitted: 0,
            finished,
            worker: Worker::Running,
            stalled_frames: 0,
            replan: false,
            request,
            replies,
            forecast: None,
            crossing: None,
            previous: None,
            manual_peak: None,
            ready: Default::default(),
            near: Default::default(),
            deferred: None,
            pending: 0,
            prefetch_near: true,
            revisit: Revisit::default(),
        }
    }
    fn cancel(&mut self) {
        self.serial.fetch_add(1, Ordering::AcqRel);
        self.pending = 0;
        self.deferred = None;
    }
    // 只由 Landscape::begin_frame 调用，固定步跨区、pose 和离屏 prepare 不重复扣帧。
    pub fn poll_frame(&mut self, active: bool) {
        let before = self.pending;
        self.poll();
        if !active || self.pending < before || (self.pending == 0 && self.deferred.is_none()) {
            self.stalled_frames = 0;
            return;
        }
        self.stalled_frames += 1;
        if self.stalled_frames == MAX_STALLED_FRAMES {
            // 不等待慢盘、不开第二条线程。保留已到达页，撤销其余请求，活动圈仍由同步路径补全。
            self.cancel();
            self.stalled_frames = 0;
            self.worker = Worker::Draining;
        }
    }
    pub fn poll(&mut self) {
        if self.worker == Worker::Closed {
            return;
        }
        for _ in 0..2 {
            match self.replies.try_recv() {
                Ok(reply) => self.accept(reply),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.cancel();
                    self.worker = Worker::Closed;
                    return;
                }
            }
        }
        if self.worker == Worker::Draining
            && self.finished.load(Ordering::Acquire) == self.submitted
        {
            self.worker = Worker::Running;
            self.replan = true;
        }
    }
    #[cfg(test)]
    pub(super) fn assert_resident_limits(&self) {
        let bases = self.ready.len() + self.revisit.bases.len();
        let details = self.near.len() + self.revisit.details.len();
        assert!(bases <= 11 && details <= 7);
        // pending 含本代未接收的产物，同一页不能同时占用回访和预取槽。
        assert!(bases + details + self.pending <= 18);
        assert!(
            self.ready
                .keys()
                .all(|k| !self.revisit.bases.contains_key(k))
        );
        assert!(
            self.near
                .keys()
                .all(|k| !self.revisit.details.contains_key(k))
        );
    }
    #[cfg(test)]
    pub(super) fn disconnect_for_test(&mut self) {
        let (request, jobs) = mpsc::sync_channel(1);
        drop(jobs);
        self.request = request;
        let (replies, received) = mpsc::sync_channel(2);
        drop(replies);
        self.replies = received;
        self.poll();
        debug_assert!(self.pending == 0 && self.deferred.is_none());
    }
    pub fn congested(&self) -> bool {
        // 仅有可丢弃的缓存回写时，不据此降低画质。
        self.pending >= 4 || (self.pending != 0 && self.deferred.is_some())
    }
    pub fn detail_policy(&mut self, enabled: bool) {
        if self.prefetch_near != enabled {
            self.prefetch_near = enabled;
            // 不能清空移动方向，否则停在边界时切档会把已到达的基础页也剔除。
            self.replan = true;
            self.near.clear();
            self.revisit.details.clear();
            self.cancel();
        }
    }
    fn accept(&mut self, reply: Reply) {
        if reply.serial == self.serial.load(Ordering::Acquire) {
            self.pending = self.pending.saturating_sub(1);
            match reply.page {
                Built::Base(page) => {
                    self.ready.insert(reply.cell, page);
                }
                Built::Near(items) => {
                    self.near.insert(reply.cell, items);
                }
            }
        }
    }
    pub fn take(&mut self, k: Cell) -> Option<Page> {
        self.ready
            .remove(&k)
            .or_else(|| self.revisit.bases.remove(&k))
    }
    pub fn take_near(&mut self, k: Cell) -> Option<Vec<DrawObject>> {
        self.near
            .remove(&k)
            .or_else(|| self.revisit.details.remove(&k))
    }
    pub fn suspend(&mut self) {
        // 切入后台只保留当前可见地块。旧任务即使已经在发送结果也不能覆盖恢复后的窗口。
        self.cancel();
        self.forecast = None;
        self.crossing = None;
        self.previous = None;
        self.manual_peak = None;
        self.stalled_frames = 0;
        self.ready.clear();
        self.near.clear();
        self.revisit = Revisit::default();
        while self.replies.try_recv().is_ok() {}
    }
    pub fn request(
        &mut self,
        w: &Spec,
        at: Point,
        route: &VecDeque<Cell>,
        active: &BTreeMap<Cell, Page>,
        retired: Vec<(Cell, Arc<Grid>)>,
    ) {
        let last = self.previous.replace(at);
        let (mut next, mut crossing) = along_route(at, route);
        if route.is_empty() {
            // 出生和恢复首帧没有移动依据，不为静止的边角额外建 11+7 块。
            // 越过分界线后，只有确实回头才预取刚卸载的反向区域。
            let prev = last.unwrap_or(at);
            let old = self
                .forecast
                .filter(|(k, _)| *k == next.0)
                .map_or((0, 0), |(_, d)| d);
            let mut peak = self.manual_peak.unwrap_or(prev);
            next.1 = (
                manual_axis(at[0], prev[0], next.1.0, old.0, &mut peak[0]),
                manual_axis(at[1], prev[1], next.1.1, old.1, &mut peak[1]),
            );
            crossing = if self.forecast == Some(next) && self.manual_peak == Some(peak) {
                self.crossing
            } else {
                first_seam(at, prev, next, self.crossing)
            };
            self.manual_peak = Some(peak);
        } else {
            self.manual_peak = None;
        }
        if self.worker != Worker::Running {
            // 线程未恢复时仅更新当前位置和方向；换圈后不让旧预取和新的折返页重复占槽。
            if self.forecast.is_some_and(|(center, _)| center != next.0) {
                self.ready.clear();
                self.near.clear();
            }
            self.forecast = Some(next);
            self.crossing = crossing;
            return;
        }
        // 相同的东北方向可能先向东，也可能先向北。跨区顺序变化时沿用已到达的页，
        // 仅重排未完成的请求。每帧最多看两块长的路点，不遍历上千米的整条路线。

        if self.replan || self.forecast != Some(next) || self.crossing != crossing {
            self.replan = false;
            self.forecast = Some(next);
            self.crossing = crossing;
            let serial = self.serial.fetch_add(1, Ordering::AcqRel) + 1;
            let mut todo = upcoming(w, next);
            self.ready.retain(|k, _| todo.contains(k));
            Revisit::reserve(&mut self.revisit.bases, &todo, 11);
            todo.retain(|k| !self.ready.contains_key(k) && !self.revisit.bases.contains_key(k));
            let wanted = if w.view == View::Flat || !self.prefetch_near {
                Vec::new()
            } else {
                strip(w, next, 1)
            };
            self.near.retain(|k, _| wanted.contains(k));
            Revisit::reserve(&mut self.revisit.details, &wanted, 7);
            let mut loads = Vec::with_capacity(wanted.len() + todo.len());
            for cell in wanted {
                if !self.near.contains_key(&cell)
                    && !self.revisit.details.contains_key(&cell)
                    && let Some(page) = active.get(&cell)
                {
                    loads.push(Load {
                        cell,
                        detail: Some(Arc::clone(&page.grid)),
                    });
                }
            }
            loads.extend(todo.into_iter().map(|cell| Load { cell, detail: None }));
            if let Some(first) = crossing {
                let ((x, z), (dx, dz)) = next;
                loads.sort_by_key(|job| job.priority(first, (x + dx, z + dz)));
            }
            self.pending = loads.len();
            if self.pending == 0 && retired.is_empty() {
                self.deferred = None;
                return;
            }
            self.deferred = Some(Request {
                serial,
                loads,
                retired,
            });
        }
        if let Some(req) = self.deferred.take() {
            let serial = req.serial;
            match self.request.try_send(req) {
                Err(mpsc::TrySendError::Full(req)) => self.deferred = Some(req),
                Err(mpsc::TrySendError::Disconnected(_)) => {
                    self.cancel();
                    self.worker = Worker::Closed;
                }
                Ok(()) => self.submitted = serial,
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
#[path = "stream_pressure_tests.rs"]
mod pressure_tests;

#[cfg(test)]
mod tests {
    use super::super::data::fixture;
    use super::*;

    #[test]
    fn pressure_counts_only_requested_current_layers() {
        let w = fixture();
        let p = forecast([15., 15.]);
        let active = strip(&w, p, 1)
            .into_iter()
            .map(|k| (k, Page::generate(&w, k)))
            .collect();
        let mut worker = Stream::new(&w, &std::env::temp_dir()).unwrap();
        let route = VecDeque::from([(16, 16)]);
        worker.request(&w, [15., 15.], &route, &active, vec![]);
        assert_eq!(worker.pending, 18);
        assert!(worker.congested());
        let old = worker.serial.load(Ordering::Acquire);
        worker.detail_policy(false);
        worker.request(&w, [15., 15.], &route, &active, vec![]);
        assert_eq!(worker.pending, 11);
        worker.accept(Reply {
            serial: old,
            cell: (2, 2),
            page: Built::Near(vec![]),
        });
        assert_eq!(worker.pending, 11);
        assert!(worker.near.is_empty());
        worker.suspend();
        assert!(!worker.congested());
    }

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
    fn crossing_order_reprioritizes_even_with_the_same_diagonal_forecast() {
        let w = fixture();
        let p = [15.5, 15.5];
        let plan = forecast(p);
        let active = strip(&w, plan, 1)
            .into_iter()
            .map(|k| (k, Page::generate(&w, k)))
            .collect();
        let mut worker = Stream::new(&w, Path::new("")).unwrap();
        let wait = std::time::Duration::from_secs(8);
        let east = VecDeque::from([(16, 15), (16, 16)]);
        let south = VecDeque::from([(15, 16), (16, 16)]);
        worker.request(&w, p, &east, &active, vec![]);
        let late = worker.replies.recv_timeout(wait).unwrap();
        assert_eq!(late.cell, (3, 0));
        assert!(matches!(&late.page, Built::Base(_)));
        worker.request(&w, p, &south, &active, vec![]);
        let current = worker.serial.load(Ordering::Acquire);
        assert_ne!(late.serial, current);
        worker.accept(late);
        let mut accepted = Vec::new();
        while accepted.len() < 8 {
            let reply = worker.replies.recv_timeout(wait).unwrap();
            if reply.serial == current {
                accepted.push((reply.cell, matches!(&reply.page, Built::Near(_))));
            }
            worker.accept(reply);
        }
        // 第一条边缺五个基础块、三份近景，拐弯后的第二条边不能抢占这些槽位。
        assert_eq!(accepted[0], ((0, 3), false));
        assert!(
            accepted[..5]
                .iter()
                .all(|&((_, z), detail)| z == 3 && !detail)
        );
        assert!(
            accepted[5..]
                .iter()
                .all(|&((_, z), detail)| z == 2 && detail)
        );
        assert_eq!(worker.pending, 10);
    }

    #[test]
    fn manual_diagonal_loads_the_first_seam_and_ignores_stick_jitter() {
        let w = fixture();
        let at = [15., 15.];
        let plan = forecast(at);
        assert_eq!(first_seam(at, [14.,14.9], plan, None), Some((1,0)));
        assert_eq!(first_seam(at, [14.9,14.], plan, None), Some((0,1)));
        assert_eq!(first_seam(at, [14.,14.1], plan, Some((0,1))), Some((0,1)));
        assert_eq!(first_seam(at, at, plan, Some((0,1))), Some((0,1)));
        assert_eq!(first_seam([-15.,-15.], [-14.9,-14.], forecast([-15.,-15.]), None), Some((-1,-2)));

        let mut worker = Stream::new(&w, Path::new("")).unwrap();
        let active = strip(&w, plan, 1).into_iter().map(|k| (k, Page::generate(&w,k))).collect();
        let wait = std::time::Duration::from_secs(8);
        worker.request(&w, [14.,14.9], &VecDeque::new(), &active, vec![]);
        worker.request(&w, at, &VecDeque::new(), &active, vec![]);
        let late = worker.replies.recv_timeout(wait).unwrap();
        assert_eq!(late.cell, (3,0));
        assert!(matches!(late.page, Built::Base(_)));
        worker.request(&w, [15.01,15.5], &VecDeque::new(), &active, vec![]);
        let current = worker.serial.load(Ordering::Acquire);
        assert_ne!(current,late.serial);
        worker.accept(late);
        assert!(worker.ready.is_empty());
        for _ in 0..24 {
            let reply = worker.replies.recv_timeout(wait).unwrap();
            if reply.serial == current {
                assert_eq!(reply.cell, (0,3));
                assert!(matches!(reply.page, Built::Base(_)));
                worker.accept(reply);
                worker.assert_resident_limits();
                return;
            }
        }
        panic!("未收到转向后的首个地块");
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
        let (planned, crossing) = along_route([8., -8.], &route);
        assert_eq!(crossing, Some((1, -1)));
        assert_eq!(planned, ((0, -1), (1, 1)));
        let cells = upcoming(&w, planned);
        assert_eq!(cells.len(), 11);
        assert!(cells.contains(&(3, 2)));
        assert!(Store::open(Path::new(".")).is_none());
    }

    #[test]
    fn near_promotions_are_bounded_and_stale_layers_are_discarded() {
        let w = fixture();
        let direction = forecast([15., 15.]);
        let wanted = strip(&w, direction, 1);
        assert_eq!(wanted.len(), 7);
        let active = wanted.iter().map(|&k| (k, Page::generate(&w, k))).collect();
        let mut worker = Stream::new(&w, &std::env::temp_dir()).unwrap();
        worker.request(&w, [8., 8.], &VecDeque::new(), &active, vec![]);
        worker.request(&w, [15., 15.], &VecDeque::new(), &active, vec![]);
        for _ in 0..7 {
            let reply = worker
                .replies
                .recv_timeout(std::time::Duration::from_secs(8))
                .unwrap();
            worker.accept(reply);
        }
        assert_eq!(worker.near.len(), 7);
        for k in wanted {
            assert_eq!(
                worker.near[&k].iter().map(|o| &o.shape).collect::<Vec<_>>(),
                super::super::detail::near(&w, k, &active[&k].grid)
                    .iter()
                    .map(|o| &o.shape)
                    .collect::<Vec<_>>()
            );
        }
        worker.suspend();
        assert!(worker.near.is_empty());
    }

    #[test]
    fn round_trips_keep_hot_chunks_and_reuse_corrupt_slots_without_growing() {
        let mut w = fixture();
        w.radius = 1024;
        let mut store = Store::open(&std::env::temp_dir()).unwrap();
        let hot = (-2, 0);
        let original = Grid::build(&w, hot, None);
        store.put(hot, &original).unwrap();
        // 居民区与远郊之间持续往返，冷页总量超过物理槽数四倍。
        for i in 0..(SLOTS * 4) {
            let k = ((i % 20) as i32, (i / 20) as i32);
            store.put(k, &Grid::build(&w, k, None)).unwrap();
            if i % 17 == 0 {
                assert_eq!(store.get(&w, hot).unwrap().points, original.points);
                store.put(hot, &original).unwrap();
            }
            assert_eq!(store.recent.len(), store.index.len());
        }
        let k = (2, 19);
        let victim = store.index[&k].0;
        store.file.seek(SeekFrom::Start((victim * PAGE_BYTES) as u64)).unwrap();
        store.file.write_all(&[255; 24]).unwrap();
        assert!(store.get(&w, k).is_none());
        store.put(k, &Grid::build(&w, k, None)).unwrap();
        assert_eq!(store.index[&k].0, victim);
        for key in store.recent.clone() { assert!(store.get(&w, key).is_some()); }
        assert_eq!(store.get(&w, hot).unwrap().points, original.points);
        assert_eq!(store.file.metadata().unwrap().len(), (SLOTS * PAGE_BYTES) as u64);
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
    fn manual_forecast_suppresses_idle_and_false_reversals() {
        let mut w = fixture();
        w.view = View::Flat;
        let mut worker = Stream::new(&w, &std::env::temp_dir()).unwrap();
        let mut sample = |x| {
            worker.request(&w, [x, 0.], &VecDeque::new(), &BTreeMap::new(), vec![]);
            worker.forecast.unwrap()
        };
        assert_eq!(sample(0.), ((0, 0), (0, 0)));
        assert_eq!(sample(15.), ((0, 0), (1, 0)));
        assert_eq!(sample(15.), ((0, 0), (1, 0)));
        assert_eq!(sample(16.), ((1, 0), (0, 0)));
        assert_eq!(sample(16.1), ((1, 0), (0, 0)));
        assert_eq!(sample(16.), ((1, 0), (-1, 0)));
    }

    #[test]
    fn a_delayed_request_cannot_overwrite_a_new_forecast() {
        let mut w = fixture();
        w.view = View::Flat;
        let mut worker = Stream::new(&w, &std::env::temp_dir()).unwrap();
        worker.request(&w, [8., 8.], &VecDeque::new(), &BTreeMap::new(), vec![]);
        worker.request(&w, [15., 8.], &VecDeque::new(), &BTreeMap::new(), vec![]);
        let late = worker
            .replies
            .recv_timeout(std::time::Duration::from_secs(8))
            .unwrap();
        assert_eq!(late.cell, (3, 0));
        worker.request(&w, [-15., 8.], &VecDeque::new(), &BTreeMap::new(), vec![]);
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
            page: Built::Base(page),
        });
        assert!(worker.ready.is_empty());
        assert!(worker.forecast.is_none() && worker.deferred.is_none());
    }
}
