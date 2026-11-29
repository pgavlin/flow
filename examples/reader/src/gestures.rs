//! Shared native/web touch normalization, independent of document actions.
use std::{collections::BTreeMap, time::Duration};
use winit::event::TouchPhase;

#[derive(Debug, PartialEq)]
pub enum Gesture {
    Begin((f32, f32)),
    Pan((f32, f32)),
    End { delta: (f32, f32) },
    Tap((f32, f32)),
    Context((f32, f32)),
    Zoom { factor: f32, focal: (f32, f32) },
    Cancel,
}
struct Contact {
    start: (f32, f32),
    point: (f32, f32),
}
#[derive(Default)]
pub struct Touches {
    contacts: BTreeMap<u64, Contact>,
    started: Option<Duration>,
    multi: bool,
    moved: bool,
    consumed: bool,
    center: (f32, f32),
}
impl Touches {
    pub fn is_multi(&self) -> bool {
        self.multi
    }
    pub fn deadline(&self) -> Option<Duration> {
        if !self.multi && !self.moved && !self.consumed && self.contacts.len() == 1 {
            self.started.map(|s| s + Duration::from_millis(500))
        } else {
            None
        }
    }
    pub fn tick(&mut self, now: Duration) -> Option<Gesture> {
        if self.deadline().is_some_and(|d| now >= d) {
            self.consumed = true;
            return self
                .contacts
                .values()
                .next()
                .map(|c| Gesture::Context(c.start));
        }
        None
    }
    pub fn cancel(&mut self) {
        *self = Self::default();
    }
    fn pair(&self) -> Option<((f32, f32), f32)> {
        let mut iter = self.contacts.values();
        let a = iter.next()?.point;
        let b = iter.next()?.point;
        Some((
            ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5),
            (a.0 - b.0).hypot(a.1 - b.1),
        ))
    }
    pub fn input(
        &mut self,
        id: u64,
        phase: TouchPhase,
        point: (f32, f32),
        now: Duration,
    ) -> Vec<Gesture> {
        let mut events = Vec::new();
        if phase == TouchPhase::Started {
            if self.contacts.is_empty() {
                self.cancel();
                self.started = Some(now);
                events.push(Gesture::Begin(point));
            }
            self.contacts.insert(
                id,
                Contact {
                    start: point,
                    point,
                },
            );
            if self.contacts.len() > 1 {
                self.multi = true;
                events.push(Gesture::Cancel);
                self.center = self.pair().unwrap().0;
            }
            return events;
        }
        if !self.contacts.contains_key(&id) {
            return events;
        }
        if phase == TouchPhase::Cancelled {
            self.cancel();
            events.push(Gesture::Cancel);
            return events;
        }
        let pair = self.pair();
        let c = self.contacts.get_mut(&id).unwrap();
        c.point = point;
        if (point.0 - c.start.0).hypot(point.1 - c.start.1) >= 5.0 {
            self.moved = true;
        }
        if phase == TouchPhase::Moved {
            if !self.consumed {
                if let (Some((old_center, old_distance)), Some((center, distance))) =
                    (pair, self.pair())
                {
                    if self.moved {
                        events.push(Gesture::Pan((
                            center.0 - old_center.0,
                            center.1 - old_center.1,
                        )));
                        if old_distance > 1.0 && distance > 1.0 {
                            events.push(Gesture::Zoom {
                                factor: distance / old_distance,
                                focal: center,
                            });
                        }
                    }
                } else if !self.multi && self.moved {
                    events.push(Gesture::Pan(point));
                }
            }
        } else if phase == TouchPhase::Ended {
            let c = self.contacts.remove(&id).unwrap();
            if self.contacts.is_empty() {
                if !self.consumed {
                    if self.multi {
                        if !self.moved
                            && now - self.started.unwrap_or(now) < Duration::from_millis(400)
                        {
                            events.push(Gesture::Context(self.center));
                        }
                    } else if !self.moved {
                        events.push(Gesture::Tap(point));
                    } else {
                        events.push(Gesture::End {
                            delta: (c.start.0 - point.0, c.start.1 - point.1),
                        });
                    }
                }
                events.push(Gesture::Cancel);
                self.cancel();
            }
        }
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn long_press_consumes_release() {
        let mut t = Touches::default();
        t.input(1, TouchPhase::Started, (10.0, 20.0), Duration::ZERO);
        assert_eq!(
            t.tick(Duration::from_millis(500)),
            Some(Gesture::Context((10.0, 20.0)))
        );
        assert_eq!(
            t.input(
                1,
                TouchPhase::Ended,
                (10.0, 20.0),
                Duration::from_millis(600)
            ),
            vec![Gesture::Cancel]
        );
    }
    #[test]
    fn two_finger_tap_is_not_two_primary_taps() {
        let mut t = Touches::default();
        t.input(1, TouchPhase::Started, (10.0, 20.0), Duration::ZERO);
        t.input(2, TouchPhase::Started, (30.0, 20.0), Duration::ZERO);
        assert!(t.deadline().is_none());
        t.input(
            1,
            TouchPhase::Ended,
            (10.0, 20.0),
            Duration::from_millis(100),
        );
        assert_eq!(
            t.input(
                2,
                TouchPhase::Ended,
                (30.0, 20.0),
                Duration::from_millis(110)
            ),
            vec![Gesture::Context((20.0, 20.0)), Gesture::Cancel]
        );
    }
    #[test]
    fn pinch_suppresses_context_and_tap() {
        let mut t = Touches::default();
        t.input(1, TouchPhase::Started, (10.0, 20.0), Duration::ZERO);
        t.input(2, TouchPhase::Started, (30.0, 20.0), Duration::ZERO);
        let events = t.input(
            2,
            TouchPhase::Moved,
            (60.0, 20.0),
            Duration::from_millis(50),
        );
        assert!(events.iter().any(|e| matches!(e, Gesture::Zoom { .. })));
        t.input(
            1,
            TouchPhase::Ended,
            (10.0, 20.0),
            Duration::from_millis(100),
        );
        assert_eq!(
            t.input(
                2,
                TouchPhase::Ended,
                (60.0, 20.0),
                Duration::from_millis(110)
            ),
            vec![Gesture::Cancel]
        );
    }
}
