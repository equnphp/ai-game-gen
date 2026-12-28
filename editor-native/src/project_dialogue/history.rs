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
}
impl Page {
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
