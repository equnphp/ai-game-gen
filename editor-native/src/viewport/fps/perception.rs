//! 普通 3D 枪战的固定步感知。记住的是最后一次看见或听见的位置，遮挡后不追踪玩家坐标。
use super::*;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Patrol,
    Listen,
    Search,
    Alert,
    Engage,
    Flank,
}
pub(super) struct Sense {
    home: V,
    far: V,
    outbound: bool,
    face: V,
    mark: V,
    mode: Mode,
    since: u64,
    seen: u64,
    heard: u64,
}
fn distance(a: V, b: V) -> f32 {
    (a[0] - b[0]).hypot(a[2] - b[2])
}
fn direction(a: V, b: V) -> V {
    let d = math::sub(b, a);
    math::normalize([d[0], 0., d[2]]).unwrap_or([0., 0., 1.])
}
impl Sense {
    pub(super) fn new(at: V, arena: &Arena, player: V, index: usize) -> Self {
        let sign = if index % 2 == 0 { 1. } else { -1. };
        let far = [
            [3.5 * sign, 0., 1.],
            [-3.5 * sign, 0., -1.],
            [0., 0., 3.5],
            [0., 0., -3.5],
        ]
        .into_iter()
        .filter_map(|v| arena.nearest(math::add(at, v)))
        .find(|&cell| {
            distance(at, arena.center(cell)) > 1.5
                && arena.nearest(at).is_some_and(|home| {
                    route(arena.w, arena.h, &arena.cost, home, cell, true).is_some()
                })
        })
        .map(|cell| arena.center(cell))
        .unwrap_or(at);
        Self {
            home: at,
            far,
            outbound: true,
            face: player,
            mark: at,
            mode: Mode::Patrol,
            since: 0,
            seen: 0,
            heard: 0,
        }
    }
    fn enter(&mut self, m: Mode, tick: u64, point: V) {
        if self.mode != m {
            self.since = tick;
        }
        self.mode = m;
        self.mark = point;
        self.face = point;
    }
    // 队长只下达移动目的地。身体朝向使用最后一次真实观察结果，不朝墙后的相机转动。
    pub(super) fn direct(
        &mut self,
        tick: u64,
        point: V,
        visible: bool,
        moving: bool,
        listening: bool,
    ) {
        self.enter(
            if listening {
                Mode::Listen
            } else if moving {
                Mode::Flank
            } else if visible {
                Mode::Engage
            } else {
                Mode::Search
            },
            tick,
            point,
        );
    }

    pub(super) fn patrol(&mut self, tick: u64, at: V) -> V {
        if distance(at, if self.outbound { self.far } else { self.home }) < 0.45 {
            self.outbound = !self.outbound;
        }
        self.enter(
            Mode::Patrol,
            tick,
            if self.outbound { self.far } else { self.home },
        );
        self.mark
    }

    pub(super) fn gaze(&self) -> V {
        self.face
    }
}
impl Battle {
    pub fn ready_to_throw(&self, tick: u64) -> bool {
        self.mission.is_none() && tick >= self.next_decoy
    }
    // 投掷方向由本次镜头决定，逐段裁剪到墙前，再按落地点广播声音。
    pub fn noisy_action(&mut self, eye: V, dir: V, tick: u64, throw: bool, shot: bool) {
        if self.mission.is_some() {
            return;
        }
        if throw && self.ready_to_throw(tick) {
            let mut at = eye;
            for k in 1..=48 {
                let t = k as f32 / 48.;
                let p = [
                    eye[0] + 12. * dir[0] * t,
                    eye[1] * (1. - t) + 4.5 * t * (1. - t),
                    eye[2] + 12. * dir[2] * t,
                ];
                if self
                    .arena
                    .obstacles
                    .iter()
                    .any(|[a, b]| (0..3).all(|i| p[i] >= a[i] && p[i] <= b[i]))
                    || p[0] < self.arena.origin[0]
                    || p[2] < self.arena.origin[2]
                    || p[0] >= self.arena.origin[0] + self.arena.w as f32 * 0.5
                    || p[2] >= self.arena.origin[2] + self.arena.h as f32 * 0.5
                {
                    break;
                }
                at = p;
            }
            self.decoy = Some((tick + 30, at));
            self.next_decoy = tick + 270;
        }
        if shot {
            self.shot = Some(eye)
        }
    }
    pub fn cue(&self, id: &str, lang: usize) -> Option<&'static str> {
        if self.mission.is_some() {
            return None;
        }
        let mode = self
            .bots
            .iter()
            .find(|b| b.id == id && b.hp > 0)?
            .sense
            .mode;
        let labels = match mode {
            Mode::Patrol => return None,
            Mode::Listen => [
                "Listening",
                "查探",
                "查探",
                "聞き耳",
                "경청",
                "Escucha",
                "Écoute",
            ],
            Mode::Search => [
                "Searching",
                "搜索",
                "搜尋",
                "捜索",
                "수색",
                "Busca",
                "Recherche",
            ],
            Mode::Alert => ["Alert", "警戒", "警戒", "警戒", "경계", "Alerta", "Alerte"],
            Mode::Engage => return None,
            Mode::Flank => [
                "Flanking",
                "包抄",
                "包抄",
                "側面へ",
                "우회",
                "Flanqueo",
                "Contourne",
            ],
        };
        labels.get(lang).copied()
    }
    pub(super) fn stimuli(&mut self, eye: V, feet: V, tick: u64) -> Option<(V, bool)> {
        if let Some(shot) = self.shot.take() {
            return Some((shot, true));
        }
        if let Some((land, at)) = self.decoy
            && tick >= land
        {
            self.decoy = None;
            return Some((at, true));
        }
        // 实际水平位移超过静步阈值才积累脚步。原地推墙和小幅摇杆不发声。
        let step = distance(feet, self.previous_feet);
        if (0.028..0.5).contains(&step) {
            self.stride += step;
            if self.stride >= 0.72 {
                self.stride -= 0.72;
                return Some((eye, false));
            }
        } else {
            self.stride = 0.
        }
        None
    }
    pub(super) fn alert_nearby(&mut self, source: usize, at: V, tick: u64) {
        let origin = self.bots[source].at;
        let forward = direction(origin, at);
        for (j, b) in self.bots.iter_mut().enumerate() {
            if j == source
                || b.hp == 0
                || distance(b.at, origin) > 16.0
                || matches!(b.sense.mode, Mode::Engage | Mode::Flank)
            {
                continue;
            }
            let side = if j % 2 == 0 { 1. } else { -1. };
            let flank = math::add(
                at,
                [
                    4. * side * forward[2] - 2. * forward[0],
                    0.,
                    -4. * side * forward[0] - 2. * forward[2],
                ],
            );
            if let Some(cell) = self.arena.nearest(flank) {
                b.sense.enter(Mode::Flank, tick, self.arena.center(cell));
                b.next_plan = 0;
                b.waypoints.clear();
                b.goal = None;
            }
        }
    }
}
impl Bot {
    pub(super) fn perceive(
        &mut self,
        arena: &Arena,
        eye: V,
        tick: u64,
        visible: bool,
        noise: Option<(V, bool)>,
    ) -> (Cell, Motion, bool, bool, bool) {
        let s = &mut self.sense;
        let dist = distance(self.at, eye);
        let age = tick.saturating_sub(s.since);
        let sight = visible
            && (dist < 2.5
                || math::dot(direction(self.at, s.face), direction(self.at, eye)) > 0.25);
        let mut call = false;
        if s.mode == Mode::Flank && age < 196 && dist > 3. && distance(self.at, s.mark) > 0.65 {
            // 领队报告的是发现时的位置。队友在侧翼到位之前不抢主攻位。
            s.face = s.mark;
        } else if sight || tick < self.hurt {
            s.seen = tick;
            match s.mode {
                Mode::Engage => s.enter(Mode::Engage, tick, eye),
                Mode::Alert if age >= 42 => {
                    s.enter(Mode::Engage, tick, eye);
                    call = true
                }
                _ => s.enter(Mode::Alert, tick, eye),
            }
        } else {
            if matches!(s.mode, Mode::Engage | Mode::Alert) && tick.saturating_sub(s.seen) > 28
                || s.mode == Mode::Flank
            {
                s.enter(Mode::Search, tick, s.mark);
            }
            if !matches!(s.mode, Mode::Engage | Mode::Alert) {
                if let Some((point, loud)) = noise
                    && distance(self.at, point) < if loud { 17. } else { 10. }
                {
                    if loud
                        || s.mode == Mode::Search
                        || (s.mode == Mode::Listen
                            && age >= 90
                            && tick.saturating_sub(s.heard) <= 42)
                    {
                        s.enter(Mode::Search, tick, point);
                    } else {
                        if tick.saturating_sub(s.heard) > 42 {
                            s.since = tick
                        }
                        s.enter(Mode::Listen, tick, point);
                    }
                    s.heard = tick;
                } else if s.mode == Mode::Listen && tick.saturating_sub(s.heard) > 120
                    || s.mode == Mode::Search && tick.saturating_sub(s.since.max(s.heard)) > 300
                {
                    s.enter(Mode::Patrol, tick, s.home);
                }
            }
        }
        if s.mode == Mode::Patrol {
            if distance(self.at, if s.outbound { s.far } else { s.home }) < 0.45 {
                s.outbound = !s.outbound;
            }
            s.mark = if s.outbound { s.far } else { s.home };
            s.face = s.mark;
        }
        let fight = s.mode == Mode::Engage && sight;
        let d = self.brain.step(tick, dist, fight, tick < self.hurt);
        let movement = match s.mode {
            Mode::Engage if fight => d.movement,
            Mode::Patrol | Mode::Search | Mode::Flank if distance(self.at, s.mark) > 0.45 => {
                Motion::Advance
            }
            _ => Motion::Hold,
        };
        let goal = arena
            .nearest(s.mark)
            .unwrap_or_else(|| arena.nearest(self.at).expect("已验证的可走格"));
        (
            goal,
            movement,
            d.aiming || matches!(s.mode, Mode::Alert | Mode::Search),
            d.fire,
            call,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn silence_resets_suspicion_and_search_uses_last_heard_point() {
        let arena = Arena {
            origin: [-10., 0., -10.],
            w: 40,
            h: 40,
            cost: vec![1; 1600],
            obstacles: vec![],
        };
        let at = [0.; 3];
        let p = [0., 0., 6.];
        let mut bot = Bot {
            locomotion: Default::default(),
            id: "a".into(),
            slot: 0,
            at,
            hp: 100,
            phase: 0.,
            brain: Brain::new(0),
            aiming: false,
            motion: 0.,
            flash: 0,
            hurt: 0,
            reaction: None,
            limp_until: 0,
            disarm_until: 0,
            down: 0,
            waypoints: vec![],
            goal: None,
            next_plan: 0,
            sense: Sense::new(at, &arena, p, 0),
        };
        for t in 1..=101 {
            let (_, _, _, fire, _) =
                bot.perceive(&arena, p, t, false, (t % 20 == 1).then_some((p, false)));
            assert!(!fire);
            if t == 40 {
                assert_eq!(bot.sense.mode, Mode::Listen);
            }
        }
        assert_eq!(bot.sense.mode, Mode::Search);
        let other = [7., 0., 0.];
        let (goal, _, _, _, _) = bot.perceive(&arena, other, 103, false, None);
        assert_eq!(Some(goal), arena.nearest(p));
        bot.perceive(&arena, other, 405, false, None);
        assert_eq!(bot.sense.mode, Mode::Patrol);
        bot.perceive(&arena, other, 406, false, Some((other, false)));
        bot.perceive(&arena, other, 527, false, None);
        assert_eq!(bot.sense.mode, Mode::Patrol);
    }
}
