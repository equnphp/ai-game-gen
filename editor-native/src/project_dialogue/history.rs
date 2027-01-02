//! 只读翻页仅用已经落库的原文。一次浏览固定项目、对话和版本上界，新增轮次不会挤动旧页。
use super::*;
use crate::job_store::need;

pub(crate) const SIZE: usize = 30;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Query {
    pub project: Uuid,
    pub conversation: Uuid,
    pub ceiling: i64,
    pub offset: usize,
}
pub(crate) struct Page {
    pub key: Query,
    pub records: Vec<Record>,
    pub older: bool,
}
impl Query {
    pub fn latest(item: &Item) -> Self {
        Self {
            project: item.project,
            conversation: item.conversation,
            ceiling: item.version,
            offset: 0,
        }
    }
    pub fn matches(self, item: &Item) -> bool {
        self.project == item.project
            && self.conversation == item.conversation
            && self.ceiling > 0
            && self.ceiling <= item.version
            && self.offset % SIZE == 0
            && i64::try_from(self.offset).is_ok_and(|n| n < self.ceiling)
    }

    // 缓存只复用页偏移，版本前进后必须以当前已核验的页上界重新绑定。
    pub(super) fn rebase(self, latest: Query) -> Option<Query> {
        if self.project != latest.project || self.conversation != latest.conversation
            || self.ceiling <= 0 || self.ceiling > latest.ceiling || latest.offset != 0
            || self.offset % SIZE != 0
            || i64::try_from(self.offset).ok()? >= self.ceiling
        {
            return None;
        }
        Some(Query { ceiling: latest.ceiling, ..self })
    }
}
impl Page {
    // 本页由 Store 核验项目与对话作用域，制作记录使用外部会话原号。
    pub(super) fn plays(&self) -> impl Iterator<Item = (Uuid, Query)> + '_ {
        self.records.iter().filter(|r|
            r.session != self.key.conversation && r.delivery.is_none()
                && crate::gameplay::blueprint::requested(&r.user)
        ).map(|r| (r.request, self.key))
    }
    pub(super) fn latest_play(&self) -> Option<(Uuid, Query)> {
        self.plays().last()
    }
    pub fn adjacent(&self, older: bool) -> Option<Query> {
        let offset = if older {
            if !self.older {
                return None;
            }
            self.key.offset.checked_add(SIZE)?
        } else {
            self.key.offset.checked_sub(SIZE)?
        };
        Some(Query { offset, ..self.key })
    }
}

pub(super) struct Reading {
    pub key: Query,
    pub rx: mpsc::Receiver<Result<Page>>,
}
impl Client {
    pub fn read_page(&mut self, key: Query) -> bool {
        if !self.idle()
            || !self
                .index
                .items
                .get(&key.project)
                .is_some_and(|i| key.matches(i))
        {
            return false;
        }
        let (tx, rx) = mpsc::channel();
        if self
            .input
            .as_ref()
            .is_none_or(|input| input.try_send(Work::Read(key, tx)).is_err())
        {
            self.page_error = true;
            return false;
        }
        self.reading = Some(Reading { key, rx });
        self.page_error = false;
        true
    }
    pub(super) fn poll_page(&mut self) {
        let Some(pending) = self.reading.as_ref() else {
            return;
        };
        let key = pending.key;
        let result = match pending.rx.try_recv() {
            Ok(page) => page,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err(STORAGE.into()),
        };
        self.reading = None;
        // 恢复页面只接受本次请求的作用域，即使返回时间晚于切换项目。
        match result.and_then(|page| {
            need(
                page.key == key
                    && self
                        .index
                        .items
                        .get(&key.project)
                        .is_some_and(|i| key.matches(i)),
                SCOPE,
            )?;
            Ok(page)
        }) {
            Ok(page) => self.page = Some(page),
            Err(_) => self.page_error = true,
        }
    }
    pub fn is_reading(&self) -> bool {
        self.reading.is_some()
    }
}

#[cfg(test)]
mod latest_play_tests {
    use super::*;

    fn row(session: Uuid, number: u128, user: &str, delivery: Option<serde_json::Value>) -> Record {
        Record {
            request: Uuid::from_u128(number), session, hash: String::new(),
            user: user.into(), answer: "已读回".into(), delivery,
            context: vec![], decision: false,
        }
    }

    fn page(key: Query, records: Vec<Record>, older: bool) -> Page {
        Page { key, records, older }
    }

    #[test]
    fn latest_verified_play_can_be_older_than_thirty_rounds() {
        let project = Uuid::from_u128(1);
        let conversation = Uuid::from_u128(2);
        let external = Uuid::from_u128(3);
        let latest = Query { project, conversation, ceiling: 80, offset: 0 };
        let first = page(latest, (10..40).map(|n| row(conversation, n, "讨论", None)).collect(), true);
        let older_key = first.adjacent(true).unwrap();
        let mut older = (40..70).map(|n| row(conversation, n, "讨论", None)).collect::<Vec<_>>();
        older[6] = row(external, 91, "制作玩法：旧版本", None);
        older[16] = row(external, 92, "制作玩法：新版本", None);
        // 同会话的普通方案，即使文案相似，也不是外部制作回执。
        older[29] = row(conversation, 93, "制作玩法：讨论", Some(serde_json::json!({"kind":"plan"})));
        let second = page(older_key, older, true);
        let third = page(second.adjacent(true).unwrap(), vec![row(external, 90, "制作玩法：更早", None)], false);
        let selected = [&first, &second, &third].into_iter().find_map(Page::latest_play).unwrap();
        assert_eq!(selected, (Uuid::from_u128(92), older_key));
        assert_eq!(selected.1.offset, 30);
        assert!(third.adjacent(true).is_none());
    }

    #[test]
    fn cached_offset_rebinds_only_to_same_scope_and_newer_version() {
        let original = Query { project: Uuid::from_u128(1), conversation: Uuid::from_u128(2), ceiling: 80, offset: 30 };
        let latest = Query { offset: 0, ceiling: 95, ..original };
        assert_eq!(original.rebase(latest), Some(Query { ceiling: 95, ..original }));
        assert_eq!(original.rebase(Query { project: Uuid::from_u128(9), ..latest }), None);
        assert_eq!(original.rebase(Query { conversation: Uuid::from_u128(9), ..latest }), None);
        assert_eq!(original.rebase(Query { ceiling: 79, ..latest }), None);
        assert_eq!(original.rebase(Query { offset: 30, ..latest }), None);
        assert_eq!(Query { offset: 31, ..original }.rebase(latest), None);
        assert_eq!(Query { offset: 90, ..original }.rebase(latest), None);
    }

    #[test]
    fn two_productions_return_their_own_pages_after_cache_rebind() {
        let project = Uuid::from_u128(1);
        let conversation = Uuid::from_u128(2);
        let external = Uuid::from_u128(3);
        let latest = Query { project, conversation, ceiling: 80, offset: 0 };
        let first = page(latest, vec![row(external, 10, "制作玩法：新版本", None)], true);
        let second = page(first.adjacent(true).unwrap(), vec![
            row(external, 9, "制作玩法：旧版本", None),
            row(conversation, 11, "制作玩法：讨论", Some(serde_json::json!({"kind":"plan"}))),
        ], false);
        // 模拟完整扫描得到的原号和偏移；实际持久库的范围与回执由 Store 核对。
        let mut offsets = std::collections::BTreeMap::new();
        for p in [&first, &second] {
            offsets.extend(p.plays().map(|(request, key)| (request, key.offset)));
        }
        let newer = Query { ceiling: 96, ..latest };
        let mut state = pair::State::default();
        for (request, offset) in offsets {
            state.play_pages.insert(request, Query { offset, ..newer });
        }
        assert_eq!(state.play_page(Uuid::from_u128(10)), Some(newer));
        assert_eq!(state.play_page(Uuid::from_u128(9)), Some(Query { offset: SIZE, ..newer }));
        assert_eq!(state.play_page(Uuid::from_u128(11)), None);
        assert_eq!(state.play_page(Uuid::from_u128(999)), None);
        assert_eq!(first.latest_play().unwrap().0, Uuid::from_u128(10));
        assert_eq!(second.latest_play().unwrap().0, Uuid::from_u128(9));
    }
}
