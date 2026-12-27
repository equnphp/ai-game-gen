use super::*;

#[test]
fn shortest_uses_base_and_rejects_invalid_dimensions() {
    let mode = TravelCost::Shortest;
    assert_eq!(mode.validate(1, 1), Ok(()));
    assert_eq!(mode.validate(128, 128), Ok(()));
    assert_eq!(mode.validate(0, 1), Err(Error::InvalidInput));
    assert_eq!(mode.validate(1, 129), Err(Error::InvalidInput));
    assert_eq!(mode.validate(usize::MAX, 2), Err(Error::InvalidInput));
    assert_eq!(mode.lower_bound(), 1);
    assert_eq!(mode.step(usize::MAX, 14), Ok(14));
    assert_eq!(mode.step(0, u32::MAX), Ok(u32::MAX));
}

#[test]
fn economic_uses_destination_cell_and_minimum() {
    let source = [4, 2, 9, 3, 7, 5];
    let mode = TravelCost::economic(3, 2, &source).unwrap();
    assert_eq!(mode.validate(3, 2), Ok(()));
    assert_eq!(mode.validate(2, 3), Err(Error::InvalidInput));
    assert_eq!(mode.lower_bound(), 2);
    assert_eq!(mode.step(0, 10), Ok(40));
    assert_eq!(mode.step(1, 14), Ok(28));
    assert_eq!(mode.step(3, 10), Ok(30));
    assert_eq!(mode.step(5, 0), Ok(0));
    assert_eq!(mode.step(6, 10), Err(Error::InvalidInput));
}

#[test]
fn construction_requires_positive_cells_and_exact_bounds() {
    assert_eq!(TravelCost::economic(0, 1, &[]), Err(Error::InvalidInput));
    assert_eq!(TravelCost::economic(1, 0, &[]), Err(Error::InvalidInput));
    assert_eq!(
        TravelCost::economic(129, 1, &[1; 129]),
        Err(Error::InvalidInput)
    );
    assert_eq!(
        TravelCost::economic(1, 129, &[1; 129]),
        Err(Error::InvalidInput)
    );
    assert_eq!(
        TravelCost::economic(usize::MAX, 2, &[]),
        Err(Error::InvalidInput)
    );
    assert_eq!(
        TravelCost::economic(2, 2, &[1, 1, 1]),
        Err(Error::InvalidInput)
    );
    assert_eq!(
        TravelCost::economic(1, 1, &[1, 1]),
        Err(Error::InvalidInput)
    );
    // 无论格子是否可走，倍率为零都不允许进入策略。
    assert_eq!(
        TravelCost::economic(2, 2, &[1, 0, 2, 3]),
        Err(Error::InvalidInput)
    );
    assert_eq!(
        TravelCost::economic(1, 1, &[1001]),
        Err(Error::InvalidInput)
    );
    assert_eq!(
        TravelCost::economic(1, 1, &[u16::MAX]),
        Err(Error::InvalidInput)
    );
    let min = TravelCost::economic(1, 1, &[1]).unwrap();
    assert_eq!(min.lower_bound(), 1);
    let max = TravelCost::economic(128, 128, &vec![1000; 128 * 128]).unwrap();
    assert_eq!(max.validate(128, 128), Ok(()));
    assert_eq!(max.lower_bound(), 1000);
    assert_eq!(max.step(0, 10), Ok(10000));
}

#[test]
fn connector_integrates_each_crossed_cell_and_rounds_only_once() {
    let mode = TravelCost::economic(3, 1, &[1, 10, 2]).unwrap();
    assert_eq!(mode.connector([500., 500.], [2500., 500.]), Ok(115));
    assert_eq!(mode.connector([2500., 500.], [500., 500.]), Ok(115));
    let split = TravelCost::economic(2, 1, &[1, 2]).unwrap();
    assert_eq!(split.connector([940., 500.], [1060., 500.]), Ok(2));
    assert_eq!(split.connector([1060., 500.], [940., 500.]), Ok(2));
    assert_eq!(split.connector([1100., 500.], [1100., 500.]), Ok(0));
}

#[test]
fn connector_uses_half_open_cells_on_gridlines_and_corners() {
    let mode = TravelCost::economic(2, 2, &[2, 8, 3, 5]).unwrap();
    // 水平格线归上行，竖直格线归右列，反向不会切换归属。
    assert_eq!(mode.connector([500., 1000.], [1500., 1000.]), Ok(40));
    assert_eq!(mode.connector([1500., 1000.], [500., 1000.]), Ok(40));
    assert_eq!(mode.connector([1000., 500.], [1000., 1500.]), Ok(65));
    assert_eq!(mode.connector([1000., 1500.], [1000., 500.]), Ok(65));
    assert_eq!(mode.connector([500., 500.], [1500., 1500.]), Ok(50));
    assert_eq!(mode.connector([1500., 1500.], [500., 500.]), Ok(50));
}

#[test]
fn unit_multipliers_match_shortest_for_irregular_connectors() {
    let economic = TravelCost::economic(4, 3, &[1; 12]).unwrap();
    for (a, b) in [
        ([0., 0.], [3999., 2999.]),
        ([500., 500.], [1500., 1500.]),
        ([1000., 250.], [1000., 2750.]),
        ([999.999999, 1000.], [2000., 2000.]),
        ([25., 31.], [25., 31.]),
    ] {
        assert_eq!(
            economic.connector(a, b),
            TravelCost::Shortest.connector(a, b)
        );
        assert_eq!(economic.connector(a, b), economic.connector(b, a));
    }
}

#[test]
fn connector_rejects_outside_and_nonfinite_points() {
    let mode = TravelCost::economic(2, 2, &[1, 2, 3, 4]).unwrap();
    for (a, b) in [
        ([-1., 500.], [500., 500.]),
        ([500., 500.], [2000., 500.]),
        ([500., 500.], [500., 2000.]),
        ([f64::NAN, 0.], [0., 0.]),
        ([0., 0.], [f64::INFINITY, 0.]),
    ] {
        assert_eq!(mode.connector(a, b), Err(Error::InvalidInput));
        assert_eq!(mode.connector(b, a), Err(Error::InvalidInput));
    }
    assert_eq!(
        TravelCost::Shortest.connector([0., 0.], [f64::INFINITY, 0.]),
        Err(Error::InvalidInput)
    );
    assert_eq!(
        TravelCost::Shortest.connector([0., 0.], [1e20, 0.]),
        Err(Error::Limited)
    );
}

#[test]
fn immutable_copy_clone_and_checked_overflow() {
    let mut cells = [2, 3];
    let mode = TravelCost::economic(2, 1, &cells).unwrap();
    let copy = mode.clone();
    cells[0] = 99;
    assert_ne!(copy.step(0, 1).unwrap(), u32::from(cells[0]));
    assert_eq!(mode, copy);
    assert_eq!(mode.step(0, 10), Ok(20));
    assert_eq!(copy.lower_bound(), 2);
    assert_eq!(copy.step(0, u32::MAX / 2), Ok(u32::MAX - 1));
    assert_eq!(copy.step(0, u32::MAX / 2 + 1), Err(Error::Limited));
}
