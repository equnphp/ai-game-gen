//! 一个固定步内使用真实滑动折线。进入与分离按段内时间排序，再更新接触代次。
use super::{INVALID, MISSING, StaticMap, projection};
use crate::motion::{Blocker, Hit, Point, Volume};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub run_id: Uuid,
    pub tick: u64,
    pub ordinal: u32,
    pub zone_id: String,
    pub plane_id: String,
    pub actor_id: String,
    pub source_id: String,
    pub part_id: Option<String>,
    pub kind: &'static str,
    pub point: Point,
    pub normal: Option<Point>,
    pub contact_epoch: u64,
}

pub(super) struct Sources {
    pub plane: String,
    sensors: BTreeMap<String, Volume>,
    blockers: BTreeMap<String, Volume>,
}

impl Sources {
    pub fn new(map: &StaticMap, actor: &str, zone: &str) -> Result<Self, &'static str> {
        let mut sensors = BTreeMap::new();
        let mut blockers = BTreeMap::new();
        for (id, item) in map.body["shapes"].as_object().ok_or(INVALID)? {
            if item["zoneId"] != zone || item["enabled"] != true {
                continue;
            }
            let response = item["responses"]
                .get(actor)
                .unwrap_or(&item["defaultResponse"]);
            let list = match response.as_str() {
                Some("trigger") => &mut sensors,
                Some("block") => &mut blockers,
                Some("ignore") => continue,
                _ => return Err(INVALID),
            };
            list.insert(
                id.clone(),
                Volume::new(projection::shape(item)?).map_err(|_| MISSING)?,
            );
        }
        Ok(Self {
            plane: super::identity(&map.body["zones"][zone]["planeId"])?.into(),
            sensors,
            blockers,
        })
    }
    pub fn occupied(&self, id: &str, p: Point, r: u32) -> bool {
        self.blockers.get(id).is_some_and(|v| v.inside(p, r))
    }
}

#[derive(Default, Clone)]
pub(super) struct Contacts {
    // 形状 UUID 在工程全局唯一，切区时清空活动集但保留每个来源的代次。
    pub(super) epochs: BTreeMap<String, u64>,
    pub(super) active: BTreeSet<String>,
}
pub(super) struct Segment {
    pub end: Point,
    pub impact: Option<(Hit, Point, Point)>,
}

pub(super) struct Context<'a> {
    pub run: Uuid,
    pub tick: u64,
    pub actor: &'a str,
    pub zone: &'a str,
    pub sources: &'a Sources,
    pub ids: &'a [String],
    pub radius: u32,
}

struct Transition<'a> {
    id: &'a str,
    time: f64,
    kind: &'static str,
    point: Point,
    normal: Option<Point>,
}
impl Transition<'_> {
    fn start(&self) -> bool {
        matches!(self.kind, "enter" | "contactBegin")
    }
    fn sensor(&self) -> bool {
        matches!(self.kind, "enter" | "exit")
    }
}

fn at(a: Point, b: Point, t: f64) -> Point {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}
impl Contacts {
    /// 读档时只核对重叠，不调用 begin 或 emit。碰撞退距只可保持已有接触。
    pub(super) fn check_saved(
        &self,
        zones: &BTreeMap<String, Sources>,
        zone: &str,
        opened: &BTreeSet<String>,
        point: Point,
        radius: u32,
    ) -> Result<(), &'static str> {
        let here = zones.get(zone).ok_or(INVALID)?;
        if self.epochs.iter().any(|(id, &n)| {
            n == 0
                || !zones
                    .values()
                    .any(|s| s.sensors.contains_key(id) || s.blockers.contains_key(id))
        }) || here
            .sensors
            .iter()
            .any(|(id, v)| self.active.contains(id) != v.inside(point, radius))
            || self.active.iter().any(|id| {
                !self.epochs.contains_key(id)
                    || (!here.sensors.contains_key(id)
                        && (opened.contains(id)
                            || !here
                                .blockers
                                .get(id)
                                .is_some_and(|v| v.touching(point, radius))))
            })
        {
            return Err(INVALID);
        }
        Ok(())
    }

    fn begin(&mut self, id: &str) -> Result<u64, &'static str> {
        let epoch = self.epochs.entry(id.to_owned()).or_default();
        *epoch = epoch.checked_add(1).ok_or(INVALID)?;
        self.active.insert(id.to_owned());
        Ok(*epoch)
    }
    pub fn forget(&mut self, id: &str) {
        self.active.remove(id);
    }

    // 传送不派发离区奖励，也不触发落点处反向传送。真实离开时仍会有 exit。
    pub fn transported(
        &mut self,
        sources: &Sources,
        point: Point,
        r: u32,
    ) -> Result<(), &'static str> {
        self.active.clear();
        for (id, v) in &sources.sensors {
            if v.inside(point, r) {
                self.begin(id)?;
            }
        }
        Ok(())
    }
    fn emit(
        &mut self,
        ctx: &Context<'_>,
        t: Transition<'_>,
        out: &mut Vec<Event>,
    ) -> Result<(), &'static str> {
        let epoch = if t.start() {
            if self.active.contains(t.id) {
                return Ok(());
            }
            self.begin(t.id)?
        } else {
            if !self.active.remove(t.id) {
                return Ok(());
            }
            *self.epochs.get(t.id).ok_or(INVALID)?
        };
        out.push(Event {
            run_id: ctx.run,
            tick: ctx.tick,
            ordinal: out.len() as u32,
            zone_id: ctx.zone.into(),
            plane_id: ctx.sources.plane.clone(),
            actor_id: ctx.actor.into(),
            source_id: t.id.into(),
            part_id: None,
            kind: t.kind,
            point: t.point,
            normal: t.normal,
            contact_epoch: epoch,
        });
        Ok(())
    }

    pub fn trace(
        &mut self,
        ctx: Context<'_>,
        mut from: Point,
        path: &[Segment],
    ) -> Result<Vec<Event>, &'static str> {
        let r = ctx.radius;
        let mut out = Vec::new();
        if ctx.tick == 1 {
            for (id, v) in &ctx.sources.sensors {
                if v.inside(from, r) {
                    self.emit(
                        &ctx,
                        Transition {
                            id,
                            time: 0.,
                            kind: "enter",
                            point: from,
                            normal: None,
                        },
                        &mut out,
                    )?;
                }
            }
        }
        let mut pending = Vec::new();
        for segment in path {
            let to = segment.end;
            for (id, v) in &ctx.sources.sensors {
                if let Some((start, end)) = v.interval(from, to, r) {
                    if !self.active.contains(id) {
                        pending.push(Transition {
                            id,
                            time: start,
                            kind: "enter",
                            point: at(from, to, start),
                            normal: None,
                        });
                    }
                    if !v.inside(to, r) {
                        pending.push(Transition {
                            id,
                            time: end,
                            kind: "exit",
                            point: at(from, to, end),
                            normal: None,
                        });
                    }
                }
            }
            for id in &self.active {
                if let Some(body) = ctx.sources.blockers.get(id)
                    && let Some(time) = body.separation(from, to, r)
                {
                    let id = ctx.sources.blockers.get_key_value(id).ok_or(INVALID)?.0;
                    pending.push(Transition {
                        id,
                        time,
                        kind: "contactEnd",
                        point: at(from, to, time),
                        normal: None,
                    });
                }
            }
            if let Some((hit, point, intended)) = segment.impact {
                // 解算只按稳定首撞投影速度，工作流则要看到同一时间的每一个阻挡来源。
                for (index, id) in ctx.ids.iter().enumerate() {
                    let normal = if hit.blocker == Blocker::Shape(index) {
                        hit.normal
                    } else {
                        let Some(normal) = ctx
                            .sources
                            .blockers
                            .get(id)
                            .ok_or(INVALID)?
                            .normal_at(from, intended, r, hit.time)
                        else {
                            continue;
                        };
                        normal
                    };
                    pending.push(Transition {
                        id,
                        time: 1.,
                        kind: "contactBegin",
                        point,
                        normal: Some(normal),
                    });
                }
            }
            pending.sort_by(|a, b| {
                a.time
                    .total_cmp(&b.time)
                    .then_with(|| a.sensor().cmp(&b.sensor()))
                    .then_with(|| a.id.cmp(b.id))
                    .then_with(|| a.start().cmp(&b.start()))
            });
            for t in pending.drain(..) {
                self.emit(&ctx, t, &mut out)?;
            }
            from = to;
        }
        Ok(out)
    }
}
