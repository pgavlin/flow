//! Mouse multi-click normalization for winit, which does not expose click counts.
use std::time::Duration;

pub fn interval() -> Duration {
    #[cfg(target_os = "macos")]
    if let Ok(value) = Duration::try_from_secs_f64(objc2_app_kit::NSEvent::doubleClickInterval())
        && !value.is_zero()
    {
        return value;
    }
    Duration::from_millis(500)
}

#[derive(Default)]
pub struct MouseClicks {
    last: Option<Click>,
    down: bool,
}
struct Click {
    point: (f32, f32),
    time: Duration,
    interval: Duration,
    count: u8,
}
impl MouseClicks {
    pub fn cancel(&mut self) {
        self.last = None;
        self.down = false;
    }
    pub fn moved(&mut self, point: Option<(f32, f32)>) {
        if self.last.as_ref().is_some_and(|last| {
            point.is_none_or(|p| {
                !p.0.is_finite()
                    || !p.1.is_finite()
                    || (p.0 - last.point.0).hypot(p.1 - last.point.1) >= 5.0
            })
        }) {
            self.cancel();
        }
    }
    pub fn press(&mut self, point: Option<(f32, f32)>, now: Duration, interval: Duration) -> u8 {
        self.moved(point);
        let count = self
            .last
            .as_ref()
            .filter(|_| !self.down)
            .filter(|last| now.checked_sub(last.time).is_some_and(|d| d <= interval))
            .map_or(1, |last| last.count.saturating_add(1));
        self.last = point
            .filter(|p| p.0.is_finite() && p.1.is_finite())
            .map(|point| Click {
                point,
                time: now,
                interval,
                count,
            });
        self.down = true;
        count
    }
    pub fn release(&mut self, now: Duration) -> u8 {
        let count = self.last.as_ref().map_or(1, |last| last.count);
        if self
            .last
            .as_ref()
            .is_some_and(|last| now.checked_sub(last.time).is_none_or(|d| d > last.interval))
        {
            self.cancel();
        }
        self.down = false;
        count
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn click(c: &mut MouseClicks, ms: u64, interval: u64) -> u8 {
        let count = c.press(
            Some((10.0, 10.0)),
            Duration::from_millis(ms),
            Duration::from_millis(interval),
        );
        assert_eq!(c.release(Duration::from_millis(ms + 20)), count);
        count
    }
    #[test]
    fn double_and_triple_clicks_use_the_supplied_interval() {
        let mut c = MouseClicks::default();
        assert_eq!(click(&mut c, 0, 600), 1);
        assert_eq!(click(&mut c, 550, 600), 2);
        assert_eq!(click(&mut c, 1100, 600), 3);
        assert_eq!(click(&mut c, 1800, 600), 1);
        assert_eq!(click(&mut c, 2100, 200), 1);
    }
    #[test]
    fn dragging_canceling_and_long_holds_break_click_sequences() {
        let mut c = MouseClicks::default();
        click(&mut c, 0, 500);
        c.moved(Some((30.0, 10.0)));
        c.moved(Some((10.0, 10.0)));
        assert_eq!(click(&mut c, 100, 500), 1);
        c.cancel();
        assert_eq!(click(&mut c, 200, 500), 1);
        c.press(
            Some((10.0, 10.0)),
            Duration::from_millis(300),
            Duration::from_millis(500),
        );
        c.release(Duration::from_millis(900));
        assert_eq!(click(&mut c, 950, 500), 1);
        c.moved(None);
        assert_eq!(click(&mut c, 1000, 500), 1);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_interval_comes_from_appkit() {
        let seconds = objc2_app_kit::NSEvent::doubleClickInterval();
        assert!((interval().as_secs_f64() - seconds).abs() < 0.000001);
    }
}
