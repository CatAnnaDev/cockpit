use crate::canvas::Rect;

const SEND_INTERVAL: f64 = 0.08;
const HOLD: f64 = 1.2;

pub struct SliderTouch<C> {
    pub control: C,
    pub value: f32,
    sent_at: f64,
}

impl<C> SliderTouch<C> {
    pub fn new(control: C) -> Self {
        Self { control, value: 0.0, sent_at: 0.0 }
    }
}

struct Held<C> {
    control: C,
    value: f32,
    until: f64,
}

pub struct Slider<C>(Option<Held<C>>);

impl<C> Default for Slider<C> {
    fn default() -> Self {
        Self(None)
    }
}

impl<C: Copy + PartialEq> Slider<C> {
    pub fn drag(&mut self, touch: &mut SliderTouch<C>, area: Rect, x: f32, now: f64, last: bool) -> bool {
        touch.value = ((x - area.x) / area.w).clamp(0.0, 1.0);
        self.0 = Some(Held { control: touch.control, value: touch.value, until: now + HOLD });
        let due = last || now - touch.sent_at >= SEND_INTERVAL;
        if due {
            touch.sent_at = now;
        }
        due
    }

    pub fn value(&self, control: C, now: f64) -> Option<f32> {
        self.0
            .as_ref()
            .filter(|held| held.control == control && held.until > now)
            .map(|held| held.value)
    }
}
