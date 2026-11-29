use std::collections::HashMap;

use crate::{map::Vec2, protocol::Point};

use super::first_circle_entry;

const CELL: f64 = 16.0;
const CONTACT_RADIUS: f64 = 5.0;

#[cfg(test)]
thread_local! {
    pub(super) static IMPACT_CHECKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Ordered impact history with a broad-phase index on the centres. The same immutable
/// publication is shared by every aim. A query visits cells near the tested segments.
#[derive(Clone, Debug, Default)]
pub(crate) struct ContactGrid {
    points: Vec<Point>,
    cells: HashMap<(i32, i32), Vec<usize>>,
}

impl ContactGrid {
    pub(crate) fn insert(&mut self, point: Point) {
        let indices = self
            .cells
            .entry((cell(f64::from(point.x)), cell(f64::from(point.y))))
            .or_default();
        if indices.iter().all(|&index| self.points[index] != point) {
            indices.push(self.points.len());
            self.points.push(point);
        }
    }

    pub(crate) fn points(&self) -> &[Point] {
        &self.points
    }

    pub(super) fn any_before(&self, points: &[Point], passage: f64) -> bool {
        if self.cells.is_empty() {
            return false;
        }
        for (index, segment) in points.windows(2).enumerate() {
            if index as f64 >= passage {
                break;
            }
            let a = &segment[0];
            let b = &segment[1];
            let x0 = cell(f64::from(a.x.min(b.x)) - CONTACT_RADIUS);
            let x1 = cell(f64::from(a.x.max(b.x)) + CONTACT_RADIUS);
            let y0 = cell(f64::from(a.y.min(b.y)) - CONTACT_RADIUS);
            let y1 = cell(f64::from(a.y.max(b.y)) + CONTACT_RADIUS);
            for x in x0..=x1 {
                for y in y0..=y1 {
                    if self.cells.get(&(x, y)).is_some_and(|indices| {
                        indices.iter().any(|&i| {
                            #[cfg(test)]
                            IMPACT_CHECKS.with(|count| count.set(count.get() + 1));
                            let contact = &self.points[i];
                            first_circle_entry(
                                &Vec2::new(f64::from(contact.x), f64::from(contact.y)),
                                CONTACT_RADIUS,
                                segment,
                            )
                            .is_some_and(|entry| index as f64 + entry < passage)
                        })
                    }) {
                        return true;
                    }
                }
            }
        }
        false
    }
}

fn cell(position: f64) -> i32 {
    (position / CELL).floor() as i32
}

#[cfg(test)]
mod tests {
    use super::ContactGrid;
    use crate::protocol::Point;

    #[test]
    fn contact_grid_checks_segments_and_keeps_the_strict_passage_boundary() {
        let mut grid = ContactGrid::default();
        let impact = Point { x: -16.0, y: 16.0 };
        grid.insert(impact.clone());
        grid.insert(impact);
        assert_eq!(grid.points().len(), 1);

        let segment = [Point { x: -24.0, y: 21.0 }, Point { x: -8.0, y: 21.0 }];
        assert!(!grid.any_before(&segment, 0.5));
        assert!(grid.any_before(&segment, 0.51));
        let start_inside = [Point { x: -16.0, y: 16.0 }, Point { x: -30.0, y: 16.0 }];
        assert!(!grid.any_before(&start_inside, 0.0));
        assert!(grid.any_before(&start_inside, 0.01));
    }
}
