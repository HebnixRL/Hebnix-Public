use crate::raster::bary::SingleStepper;

/// Returns Some((start, end)) for the current row in the triangle. The end points are defined within the aabb of the
/// triangle so add ss_min.x to each to get the screen space coordinate. Returns None if there is no span intersecting
/// this row.
pub fn calc_row_span(
    stepper: &SingleStepper,
    max_cols: i64,
) -> Option<(i64, i64)> {
    let mut start = 0;
    let mut end = u64::MAX;
    let w = &stepper.sp_weight;
    let sx = [
        stepper.step[0].step.x,
        stepper.step[1].step.x,
        stepper.step[2].step.x,
    ];

    for i in 0..3 {
        let w = w[i];
        let sx = sx[i];
        if w < 0 {
            if sx > 0 {
                start = start.max((-w as u64).div_ceil(sx as u64));
            } else {
                return None;
            }
        } else if sx < 0 {
            end = end.min(w as u64 / sx.unsigned_abs() + 1);
        }
    }

    end = end.clamp(0, max_cols as u64);

    if start >= end {
        return None;
    }
    Some((start as i64, end as i64))
}
