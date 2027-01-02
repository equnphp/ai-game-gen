//! 只在工作流明确重新试玩或收到已核验的制作候选时保存。与正式采用簿和玩家进度物理分槽。
use super::*;
use crate::gameplay::blueprint::ui_edit::Draft;

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct AuthorPreview {
    pub source: String,
    pub proposal: Uuid,
    pub origin: Uuid,
    pub spec: Spec,
    pub ui: Option<Draft>,
}

// 对话入账晚于模型回执。一个原子槽同时保存正在交接的预览和最后已记账的一份，
// 不随轮次无限增长，重开时只由已核实的对话原号决定可见性。
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewPair {
    // 单独绑定正式版快照与 UI 修订。联合草稿的公开 revision 仍为零。
    baseline: Option<(Uuid, u64, String)>,
    latest: AuthorPreview,
    checkpoint: Option<AuthorPreview>,
}
impl PreviewPair {
    fn for_origin(&self, origin: Uuid) -> Option<&AuthorPreview> {
        std::iter::once(&self.latest)
            .chain(self.checkpoint.iter())
            .find(|p| p.origin == origin)
    }
}
impl Book {
    fn preview_key(&self) -> Result<String, &'static str> {
        key(&("gg-author-preview/1", &self.key))
    }

    // 回到原轮只取来源号，不把旧版本的内容重新赋给候选。手改产生独立提案号，仍然指向原制作回合。
    pub(crate) fn preview_links(&self) -> Result<Vec<(Uuid, Uuid)>, &'static str> {
        let id = self.preview_key()?;
        let Some(store) = ui::existing(self, &id)? else {
            return Ok(vec![]);
        };
        let Some(slot) = Slot::<PreviewPair>::read(&store, &id)? else {
            return Err(INVALID);
        };
        Ok(std::iter::once(slot.value.latest)
            .chain(slot.value.checkpoint)
            .map(|v| (v.proposal, v.origin))
            .collect())
    }

    // 已采用版变化后旧草稿不可见。该槽永远不读取或改写玩家存档。
    pub(crate) fn author_preview(
        &self,
        origin: Uuid,
        source: &str,
    ) -> Result<Option<AuthorPreview>, &'static str> {
        if origin.is_nil() || source.trim().is_empty() {
            return Ok(None);
        }
        let id = self.preview_key()?;
        let lock = SlotStore::open(&self.root, &self.key)?;
        if history(&lock, &self.key)?.last() != self.current() {
            return Err(STALE);
        }
        let Some(store) = ui::existing(self, &id)? else {
            return Ok(None);
        };
        let Some(slot) = Slot::<PreviewPair>::read(&store, &id)? else {
            return Err(INVALID);
        };
        if slot.value.baseline != ui::preview_stamp(self)? {
            return Ok(None);
        }
        let Some(value) = slot.value.for_origin(origin) else {
            return Ok(None);
        };
        if value.source != source {
            return Ok(None);
        }
        value.validate(self)?;
        Ok(Some(value.clone()))
    }

    pub(crate) fn save_author_preview(
        &self,
        previous: Option<Uuid>,
        value: AuthorPreview,
    ) -> Result<(), &'static str> {
        self.stage_author_preview(None, previous, value)
    }

    pub(crate) fn stage_author_preview(
        &self,
        confirmed: Option<Uuid>,
        previous: Option<Uuid>,
        mut value: AuthorPreview,
    ) -> Result<(), &'static str> {
        let lock = SlotStore::open(&self.root, &self.key)?;
        let editions = history(&lock, &self.key)?;
        if editions.last() != self.current()
            || editions.iter().any(|e| e.proposal == value.proposal)
            || self.current().is_some_and(|e| e.source != value.source)
        {
            return Err(STALE);
        }
        value.validate(self)?;
        let baseline = ui::preview_stamp(self)?;
        if let Some(draft) = &value.ui
            && !draft.joint
            && (self.current().is_none_or(|e| e.spec != value.spec)
                || baseline.as_ref().is_none_or(|b| b.1 != draft.revision))
        {
            return Err(STALE);
        }
        let id = self.preview_key()?;
        let store = SlotStore::open(&self.root, &id)?;
        let current = Slot::<PreviewPair>::read(&store, &id)?;
        // 正式版或独立 UI 已更新后，旧请求重放不能把旧回执改绑到新基准。
        if current.as_ref().is_some_and(|slot| {
            slot.value.baseline != baseline
                && (slot.value.latest.proposal == value.proposal
                    || slot
                        .value
                        .checkpoint
                        .as_ref()
                        .is_some_and(|p| p.proposal == value.proposal))
        }) {
            return Err(STALE);
        }
        let old = current
            .as_ref()
            .map(|slot| &slot.value)
            .filter(|old| old.baseline == baseline);
        let mut checkpoint = None;
        if let Some(previous) = previous {
            // 手改只有仍持有原预览才能写回；在新回执尚未入账时，原预览依然可用。
            if previous.is_nil() {
                return Err(INVALID);
            }
            if let Some(pair) = old {
                let prior = std::iter::once(&pair.latest)
                    .chain(pair.checkpoint.iter())
                    .find(|p| p.proposal == previous && p.source == value.source)
                    .ok_or(STALE)?;
                value.origin = prior.origin;
                if pair.latest.proposal == previous {
                    checkpoint = pair.checkpoint.clone();
                } else {
                    // 旧对话仍可手调，但它不拥有另一原号的回执，不能覆盖新预览。
                    checkpoint = Some(value);
                    value = pair.latest.clone();
                }
            } else {
                value.origin = previous;
            }
        } else if let Some(pair) = old {
            // 原号回读不会覆盖用户后来作出的调整，也不重复写入。
            if let Some(stored) = pair.for_origin(value.origin) {
                return if *stored == value {
                    Ok(())
                } else {
                    Err(CONFLICT)
                };
            }
            checkpoint = confirmed
                .and_then(|id| pair.for_origin(id))
                .or_else(|| self.current().and_then(|e| pair.for_origin(e.proposal)))
                .filter(|p| p.source == value.source)
                .cloned();
        }
        let value = PreviewPair {
            baseline,
            latest: value,
            checkpoint,
        };
        let generation = current
            .map_or(0, |s| s.generation)
            .checked_add(1)
            .ok_or(INVALID)?;
        Slot::write(&store, &id, generation, value)?;
        Ok(())
    }
}

impl AuthorPreview {
    fn validate(&self, book: &Book) -> Result<(), &'static str> {
        if self.proposal.is_nil() || self.origin.is_nil() || self.source.trim().is_empty() {
            return Err(INVALID);
        }
        self.spec.validate()?;
        if let Some(ui) = &self.ui {
            if (ui.joint && ui.revision != 0) || (!ui.joint && book.current().is_none()) {
                return Err(STALE);
            }
            if let Some(p) = &ui.definition {
                p.check(&self.spec)?;
                book.verify_art(p)?;
            }
        }
        Ok(())
    }
}

#[cfg(all(test, any(target_os = "linux", target_os = "android")))]
#[path = "edition_preview_tests.rs"]
mod edition_tests;

#[cfg(all(test, any(target_os = "linux", target_os = "android")))]
#[path = "preview_tests.rs"]
mod tests;
