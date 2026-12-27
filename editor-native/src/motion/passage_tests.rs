use super::*;

fn id(n: u8) -> Uuid {
    let mut bytes = [0_u8; 16];
    bytes[6] = 0x40;
    bytes[8] = 0x80;
    bytes[15] = n;
    Uuid::from_bytes(bytes)
}

#[test]
fn ties_use_priority_then_uuid_independent_of_input_order() {
    let (a, b, c) = (id(1), id(2), id(3));
    let mut first = PassageQueue::default();
    let mut reversed = PassageQueue::default();
    assert_eq!(
        first.elect(0, &[(c, 5), (b, 5), (a, i32::MIN)], None),
        Ok(Some(b))
    );
    assert_eq!(
        reversed.elect(0, &[(a, i32::MIN), (b, 5), (c, 5)], None),
        Ok(Some(b))
    );
    assert_eq!(first.owner(), Some(b));
    assert_eq!(reversed.owner(), Some(b));
}

#[test]
fn continuing_owner_is_retained_and_oldest_waiter_wins_after_release() {
    let (a, b, c) = (id(1), id(2), id(3));
    let mut queue = PassageQueue::default();
    assert_eq!(queue.elect(1, &[(a, 0)], None), Ok(Some(a)));
    assert_eq!(queue.elect(2, &[(b, -1), (a, 0)], None), Ok(Some(a)));
    assert_eq!(
        queue.elect(3, &[(c, i32::MAX), (a, 0), (b, -1)], None),
        Ok(Some(a))
    );
    // 等待开始时间优先于新到者的更高作者优先级。
    assert_eq!(queue.elect(4, &[(c, i32::MAX), (b, -1)], None), Ok(Some(b)));
    assert_eq!(queue.elect(5, &[(c, i32::MAX)], None), Ok(Some(c)));
    assert_eq!(queue.elect(6, &[], None), Ok(None));
}

#[test]
fn actual_occupant_preempts_and_external_occupant_blocks() {
    let (a, b, external) = (id(1), id(2), id(3));
    let mut queue = PassageQueue::default();
    assert_eq!(queue.elect(1, &[(a, 10), (b, 0)], None), Ok(Some(a)));
    assert_eq!(queue.elect(2, &[(a, 10), (b, 0)], Some(b)), Ok(Some(b)));
    assert_eq!(queue.elect(3, &[(a, 10), (b, 0)], None), Ok(Some(b)));
    assert_eq!(queue.elect(4, &[(a, 10), (b, 0)], Some(external)), Ok(None));
    assert_eq!(queue.owner(), None);
    assert_eq!(queue.elect(5, &[(a, 10), (b, 0)], None), Ok(Some(a)));
}

#[test]
fn cancellation_and_reentry_reset_waiting_age() {
    let (a, b, c) = (id(1), id(2), id(3));
    let mut queue = PassageQueue::default();
    assert_eq!(queue.elect(1, &[(a, 0), (b, 100)], Some(a)), Ok(Some(a)));
    assert_eq!(queue.elect(2, &[(a, 0), (c, 0)], None), Ok(Some(a)));
    // b 中断后重入，即使优先级高也排在连续等待的 c 之后。
    assert_eq!(
        queue.elect(3, &[(a, 0), (b, 100), (c, 0)], None),
        Ok(Some(a))
    );
    queue.remove(a);
    assert_eq!(queue.owner(), None);
    assert_eq!(queue.elect(4, &[(b, 100), (c, 0)], None), Ok(Some(c)));
    queue.remove(c);
    assert_eq!(queue.elect(5, &[(b, 100)], None), Ok(Some(b)));
    queue.remove(b);
    assert_eq!(queue.owner(), None);
}

#[test]
fn invalid_calls_are_atomic_and_do_not_advance_tick() {
    let (a, b) = (id(1), id(2));
    let mut queue = PassageQueue::default();
    assert_eq!(queue.elect(10, &[(a, 0), (b, 1)], Some(a)), Ok(Some(a)));
    assert!(queue.elect(11, &[(b, 1), (b, 2)], None).is_err());
    assert_eq!(queue.owner(), Some(a));
    assert!(queue.elect(11, &[(b, 1), (Uuid::nil(), 0)], None).is_err());
    assert!(queue.elect(11, &[(b, 1)], Some(Uuid::nil())).is_err());
    let mut wrong_version = *a.as_bytes();
    wrong_version[6] = 0x10;
    assert!(
        queue
            .elect(11, &[(Uuid::from_bytes(wrong_version), 0)], None)
            .is_err()
    );
    let mut wrong_variant = *a.as_bytes();
    wrong_variant[8] = 0;
    assert!(
        queue
            .elect(11, &[(Uuid::from_bytes(wrong_variant), 0)], None)
            .is_err()
    );
    assert_eq!(queue.owner(), Some(a));
    assert!(queue.elect(10, &[(b, 1)], None).is_err());
    assert!(queue.elect(9, &[(b, 1)], None).is_err());
    // 重试相同步号仍成功，保留先前 b 的等待时间。
    assert_eq!(queue.elect(11, &[(b, 1)], None), Ok(Some(b)));
}
