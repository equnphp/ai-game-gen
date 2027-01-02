//! 先用准星取得汇聚点。分数、受击动作和特效都等到弹道接触，开火之后才施加后坐力。
use super::{Gun, INVALID, Mat4, Ray, Run, flight, impacts, math, mp5, pick, sentinel, weapon};
use crate::viewport::effects::V;

impl Run {
    pub(super) fn cycle_weapon(&mut self) {
        // 两种写实模型各有独立缓存。先归还 AK 再沿用 MP5 与旧枪间的交换。
        if self.gun == Gun::Mp5 && !self.ak_model.is_empty() {
            let mut active = self.scene.objects.split_off(self.weapon.slot);
            self.scene.objects.append(&mut self.ak_model);
            std::mem::swap(&mut self.reserve, &mut active);
            self.ak_model = active;
            self.bounds = pick::BoundsCache::new(&self.scene);
            self.gun = Gun::Ak47;
            return;
        }
        let next = self.gun.next();
        if self.gun == Gun::Ak47 {
            let active = self.scene.objects.split_off(self.weapon.slot);
            self.scene.objects.append(&mut self.ak_model);
            self.ak_model = active;
            self.bounds = pick::BoundsCache::new(&self.scene);
        }
        if (self.gun == Gun::Mp5) != (next == Gun::Mp5) {
            let active = self.scene.objects.split_off(self.weapon.slot);
            self.scene.objects.append(&mut self.reserve);
            self.reserve = active;
            self.bounds = pick::BoundsCache::new(&self.scene);
        }
        self.gun = next;
    }

    fn aim(&mut self, eye: V, dir: V) -> Result<(), String> {
        let view = Mat4::look_at(eye, math::add(eye, dir), [0., 1., 0.])
            .and_then(|v| v.inverse())
            .ok_or(INVALID)?;
        let ray = Ray { origin: eye, dir };
        let at = match self.bounds.pick(&self.scene, &ray) {
            pick::PickOutcome::Limit => return Err("VIEWPORT_PICK_LIMIT".into()),
            pick::PickOutcome::Miss => ray.point(30.),
            pick::PickOutcome::Hit(hit) => hit.world_hit,
        };
        let motion = self.controls.motion.length();
        let tip = if self.gun == Gun::Ak47 {
            super::ak47::muzzle(view, self.tick, motion)
        } else if self.gun == Gun::Mp5 {
            mp5::muzzle(view, self.tick, motion)
        } else {
            weapon::muzzle(view, self.gun == Gun::Rail, self.tick, motion)
        };
        // 目标比枪口更近时从眼前出发，禁止从遮挡物背后反向命中。
        let muzzle = if math::dot(math::sub(at, tip), dir) <= 0.01 {
            eye
        } else {
            tip
        };
        self.rounds.launch(eye, muzzle, at, self.gun, None)
    }

    pub(super) fn advance_shots(&mut self) -> Result<(), String> {
        let (eye, dir) = self.camera();
        let defusing = self.controls.defusing();
        if let Some(m) = self.battle.as_mut().and_then(|b| b.mission.as_mut()) {
            m.holding = defusing;
        }
        let fire = self.controls.take_fire() && !defusing && self.cadence.ready(self.tick);
        if let Some(b) = &mut self.battle {
            b.noisy_action(
                eye,
                dir,
                self.tick,
                std::mem::take(&mut self.controls.throw),
                fire,
            );
        }
        if std::mem::take(&mut self.controls.frag)
            && !defusing
            && self.frags.player(eye, dir, self.tick)
        {
            self.event("grenade.thrown", None);
        }
        if fire {
            self.aim(eye, dir)?;
        }
        let stops = self
            .rounds
            .advance(&self.scene, &self.bounds, self.tick, None)?;
        if fire {
            if !self.cadence.fire(self.tick, self.gun) {
                return Err(INVALID.into());
            }
            self.shots += 1;
            self.audio.shot(self.gun, 0., 0., false);
            self.hit_flash = 0;
            self.event("shot.fired", None);
            self.kick.kick(self.gun);
        }
        for stop in stops {
            let flight::Stop::World {
                contact,
                point,
                gun,
            } = stop
            else {
                return Err(INVALID.into());
            };
            self.resolve(contact, point, gun)?;
            if self.completed() {
                break;
            }
        }
        let completed = self.completed();
        if let Some(b) = self.battle.as_mut() {
            if completed {
                b.animate(&mut self.scene, eye, self.tick);
            } else {
                let planted = b.mission.as_ref().is_some_and(|m| m.deadline.is_some());
                let landed = b.step_with_bounds(
                    &mut self.scene,
                    eye,
                    self.tick,
                    &self.bounds,
                    &mut self.impacts,
                    &self.frags,
                )?;
                for (at, gun) in b.fired_this_tick(self.tick) {
                    let (d, pan, wall) = self.frags.spatial(eye, dir, at);
                    self.audio.shot(gun, d, pan, wall);
                }
                if let Some((from, to)) = b.take_throw() {
                    self.frags.enemy(from, to, self.tick);
                }
                let dead = b.hp == 0;
                let armed = b.mission.as_ref().is_some_and(|m| m.deadline.is_some());
                let outcome = b.mission.as_ref().and_then(|m| m.outcome);
                if !planted && armed {
                    self.event("objective.planted", None)
                }
                if let Some(result) = outcome {
                    use super::combat::mission::ResultKind::*;
                    self.event(
                        match result {
                            Defused => "objective.defused",
                            Detonated => "objective.detonated",
                            Fallen => "round.lost",
                            Held => "objective.held",
                            Cleared => "squad.cleared",
                        },
                        None,
                    );
                }
                for _ in 0..landed {
                    self.event("player.hit", None);
                }
                if dead {
                    self.event("player.down", None);
                }
            }
        }
        if !self.completed() && !self.dead() {
            for point in self.frags.advance(self.tick, eye, dir, &mut self.audio) {
                self.event("grenade.blast", None);
                if let Some(b) = self.battle.as_mut() {
                    let before = b.hp;
                    b.blast(point, self.tick, &self.scene, &self.bounds, eye);
                    let lost = before.saturating_sub(b.hp);
                    let down = b.hp == 0;
                    let fallen = self
                        .targets
                        .iter()
                        .filter(|id| !self.hits.contains(*id) && b.health(id) == Some(0))
                        .cloned()
                        .collect::<Vec<_>>();
                    b.animate(&mut self.scene, eye, self.tick);
                    if lost > 0 {
                        self.event("player.hit", None);
                        if down {
                            self.event("player.down", None)
                        }
                    }
                    for id in fallen {
                        self.event("enemy.down", Some(&id));
                        self.hits.insert(id);
                    }
                    if self.completed() && !self.dead() {
                        self.event("run.completed", None);
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn resolve(
        &mut self,
        contact: pick::Contact,
        point: V,
        gun: Gun,
    ) -> Result<(), String> {
        if let Some(record) =
            impacts::Impact::record(&self.scene, contact, point, self.tick, gun == Gun::Rail)
        {
            self.impacts.push(record);
        }
        let obj = self.scene.objects.get(contact.slot).ok_or(INVALID)?;
        if !self.targets.contains(&obj.id) || self.hits.contains(&obj.id) {
            return Ok(());
        }
        let id = obj.id.clone();
        let mut detail = None;
        let result = if let Some(b) = &mut self.battle {
            let (zone, damage, down) =
                b.strike(&id, contact.slot, gun, self.tick).ok_or(INVALID)?;
            detail = Some((zone, damage));
            if down { "enemy.down" } else { "enemy.hit" }
        } else {
            self.scene.objects[contact.slot].color = [0.10, 0.90, 0.67];
            "target.hit"
        };
        self.hit_flash = self.tick + 14;
        self.event(result, Some(&id));
        // 保留同一发弹丸的武器与部位，换枪和迟到的接触都不能改变已发射参数。
        if let Some((part, amount)) = detail
            && let Some(event) = self.events.last_mut()
        {
            use sentinel::Zone::*;
            event["part"] = match part {
                Head => "head",
                Torso => "torso",
                LeftArm => "leftArm",
                RightArm => "rightArm",
                LeftLeg => "leftLeg",
                RightLeg => "rightLeg",
                Weapon => "weapon",
            }
            .into();
            event["weapon"] = gun.label().into();
            event["damage"] = amount.into();
        }
        if result != "enemy.hit" {
            self.hits.insert(id);
            if self.completed() {
                self.event("run.completed", None);
            }
        }
        Ok(())
    }
}
