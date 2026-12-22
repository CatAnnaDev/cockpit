use std::collections::VecDeque;

use crate::canvas::{Canvas, Color, Rect};

const DELAY: f64 = 0.15;
const RETENTION: f64 = 62.0;

#[derive(Clone, Copy)]
pub enum Series {
    Cpu,
    Gpu,
    Memory,
    Down,
    Up,
    Read,
    Write,
    Temperature,
    Power,
    Fan,
}

pub const SERIES: usize = 10;

struct Sample {
    at: f64,
    values: [f32; SERIES],
}

#[derive(Default)]
pub struct History {
    samples: VecDeque<Sample>,
    points: Vec<[f32; 2]>,
}

impl History {
    pub fn push(&mut self, at: f64, values: [f32; SERIES]) {
        self.samples.push_back(Sample { at, values });
        while self.samples.front().is_some_and(|sample| at - sample.at > RETENTION) {
            self.samples.pop_front();
        }
    }

    pub fn latest(&self, series: Series) -> f32 {
        self.samples.back().map_or(0.0, |sample| sample.values[series as usize])
    }

    pub fn peak(&self, series: &[Series], now: f64, window: f64) -> f32 {
        self.samples
            .iter()
            .rev()
            .take_while(|sample| now - sample.at <= window)
            .flat_map(|sample| series.iter().map(|&s| sample.values[s as usize]))
            .fold(0.0, f32::max)
    }

    pub fn draw(
        &mut self,
        canvas: &mut Canvas,
        area: Rect,
        series: Series,
        style: (Color, f32),
        range: (f64, f32),
        now: f64,
    ) {
        let (window, maximum) = range;
        let head = now - DELAY;
        let position = |at: f64, value: f32| {
            [
                area.x + area.w * (1.0 - (head - at) / window) as f32,
                area.y + area.h * (1.0 - (value / maximum).clamp(0.0, 1.0)),
            ]
        };
        self.points.clear();
        let mut newer: Option<(f64, f32)> = None;
        for sample in self.samples.iter().rev() {
            let current = (sample.at, sample.values[series as usize]);
            let blend = |edge: f64, newer: (f64, f32)| {
                let t = ((edge - current.0) / (newer.0 - current.0).max(1e-6)) as f32;
                position(edge, current.1 + (newer.1 - current.1) * t)
            };
            if current.0 <= head {
                if self.points.is_empty() {
                    self.points.push(match newer {
                        Some(newer) => blend(head, newer),
                        None => position(head, current.1),
                    });
                }
                let tail = head - window;
                if current.0 < tail {
                    if let Some(newer) = newer {
                        self.points.push(blend(tail, newer));
                    }
                    break;
                }
                self.points.push(position(current.0, current.1));
            }
            newer = Some(current);
        }
        canvas.curve(&self.points, area.y + area.h, style.0, style.1);
    }
}
