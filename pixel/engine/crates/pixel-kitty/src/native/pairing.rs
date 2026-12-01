use std::collections::VecDeque;
use std::time::{Duration, Instant};

use super::hover::{HoverOracle, Verdict};
use crate::native::{NativeEvent, PHASE_BEGAN};

const PAIR_WINDOW: Duration = Duration::from_millis(250);
const HOLD_LIMIT: f32 = 600.0;
const STREAM_WINDOW: Duration = Duration::from_millis(200);
const CONFIRM_WINDOW: Duration = Duration::from_millis(150);
const CONFIRM_TRAVEL: f32 = 200.0;

pub(crate) struct NativePairing {
    held: VecDeque<(f32, f32)>,
    held_travel: f32,
    undecided_since: Option<Instant>,
    unconfirmed: Option<Unconfirmed>,
    last_precise: Option<Instant>,
    paired: bool,
    rejected: bool,
    ready: Vec<(f32, f32)>,
    marks: Vec<(usize, Mark)>,
    zoom: f32,
}

struct Unconfirmed {
    since: Instant,
    travel: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    Unconfirmed,
    Confirmed,
    Rejected,
}

impl NativePairing {
    pub fn new() -> Self {
        Self {
            held: VecDeque::new(),
            held_travel: 0.0,
            undecided_since: None,
            unconfirmed: None,
            last_precise: None,
            paired: false,
            rejected: false,
            ready: Vec::new(),
            marks: Vec::new(),
            zoom: 1.0,
        }
    }

    pub fn ingest(
        &mut self,
        events: Vec<NativeEvent>,
        scale: f32,
        now: Instant,
        hover: &mut HoverOracle,
        pane: (f32, f32),
        pad: (f32, f32),
    ) {
        if self
            .last_precise
            .is_some_and(|at| now.saturating_duration_since(at) > STREAM_WINDOW)
        {
            self.settle(Mark::Rejected);
        }
        for event in events {
            match event {
                NativeEvent::Cursor { point } => hover.note_cursor(scale_point(point, scale), now),
                NativeEvent::Window { rect } => {
                    hover.note_window(rect.map(|rect| scale_rect(rect, scale)));
                }
                NativeEvent::Zoom {
                    magnification,
                    point,
                } => {
                    if let Some(point) = point {
                        hover.note_cursor(scale_point(point, scale), now);
                    }
                    self.zoom *= 1.0 + magnification;
                }
                NativeEvent::Scroll {
                    delta_x,
                    delta_y,
                    precise,
                    phase,
                    point,
                    ..
                } => {
                    if let Some(point) = point {
                        hover.note_cursor(scale_point(point, scale), now);
                    }
                    if !precise {
                        continue;
                    }
                    self.last_precise = Some(now);
                    if phase & PHASE_BEGAN != 0 {
                        self.settle(Mark::Rejected);
                        self.forget_held();
                        self.undecided_since = None;
                        self.paired = false;
                        self.rejected = false;
                    }
                    let px = (delta_x * scale, delta_y * scale);
                    if self.paired {
                        self.ready.push(px);
                        continue;
                    }
                    if self.rejected {
                        continue;
                    }
                    match hover.verdict(now, pane, pad) {
                        // a hidden tab has the same geometry as the visible one, so the scroll is
                        // undone unless the terminal's wheel report confirms this pane
                        Verdict::Deliver if hover.calibrated() => {
                            if self.unconfirmed.is_none() {
                                self.unconfirmed = Some(Unconfirmed { since: now, travel: 0.0 });
                                self.marks.push((self.ready.len(), Mark::Unconfirmed));
                            }
                            if let Some(unconfirmed) = &mut self.unconfirmed {
                                unconfirmed.travel += px.0.abs() + px.1.abs();
                            }
                            self.ready.push(px);
                        }
                        Verdict::Deliver => {
                            self.ready.extend(self.held.drain(..));
                            self.held_travel = 0.0;
                            self.undecided_since = None;
                            self.ready.push(px);
                        }
                        Verdict::Discard => self.forget_held(),
                        Verdict::Unknown => {
                            self.undecided_since.get_or_insert(now);
                            self.hold(px);
                        }
                    }
                }
            }
        }
        if let Some(since) = self.undecided_since
            && now.saturating_duration_since(since) > PAIR_WINDOW
        {
            self.undecided_since = None;
            hover.note_absent(now);
        }
        if self.unconfirmed.as_ref().is_some_and(|unconfirmed| {
            now.saturating_duration_since(unconfirmed.since) > CONFIRM_WINDOW && unconfirmed.travel >= CONFIRM_TRAVEL
        }) {
            self.forget_held();
            self.rejected = true;
            self.settle(Mark::Rejected);
        }
    }

    pub fn on_wheel_tick(
        &mut self,
        local: Option<(f32, f32)>,
        now: Instant,
        hover: &mut HoverOracle,
    ) -> bool {
        if let Some(local) = local {
            hover.note_tick(local, now);
        }
        self.settle(Mark::Confirmed);
        self.undecided_since = None;
        self.rejected = false;
        self.ready.extend(self.held.drain(..));
        self.held_travel = 0.0;
        let streaming = self
            .last_precise
            .is_some_and(|at| now.saturating_duration_since(at) < STREAM_WINDOW);
        if streaming {
            self.paired = true;
        }
        streaming
    }

    pub fn take(&mut self) -> (f32, Vec<(f32, f32)>) {
        (
            std::mem::replace(&mut self.zoom, 1.0),
            std::mem::take(&mut self.ready),
        )
    }

    pub fn take_marks(&mut self) -> Vec<(usize, Mark)> {
        std::mem::take(&mut self.marks)
    }

    pub fn settle_due(&self) -> Option<Instant> {
        self.unconfirmed.as_ref()?;
        Some(self.last_precise? + STREAM_WINDOW + Duration::from_millis(1))
    }

    fn settle(&mut self, outcome: Mark) {
        if self.unconfirmed.take().is_some() {
            self.marks.push((self.ready.len(), outcome));
        }
    }

    pub fn reset(&mut self) {
        self.settle(Mark::Rejected);
        self.forget_held();
        self.undecided_since = None;
        self.last_precise = None;
        self.paired = false;
        self.rejected = false;
    }

    fn hold(&mut self, px: (f32, f32)) {
        self.held.push_back(px);
        self.held_travel += px.0.abs() + px.1.abs();
        while self.held_travel > HOLD_LIMIT
            && let Some((dx, dy)) = self.held.pop_front()
        {
            self.held_travel -= dx.abs() + dy.abs();
        }
    }

    fn forget_held(&mut self) {
        self.held.clear();
        self.held_travel = 0.0;
    }
}

fn scale_point(point: (f32, f32), scale: f32) -> (f32, f32) {
    (point.0 * scale, point.1 * scale)
}

fn scale_rect(rect: (f32, f32, f32, f32), scale: f32) -> (f32, f32, f32, f32) {
    (
        rect.0 * scale,
        rect.1 * scale,
        rect.2 * scale,
        rect.3 * scale,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const PANE: (f32, f32) = (800.0, 600.0);
    const PAD: (f32, f32) = (16.0, 32.0);

    fn scroll(delta_y: f32, phase: u32) -> NativeEvent {
        NativeEvent::Scroll {
            delta_x: 0.0,
            delta_y,
            precise: true,
            phase,
            point: None,
        }
    }

    fn at(delta_y: f32, phase: u32, point: (f32, f32)) -> NativeEvent {
        NativeEvent::Scroll {
            delta_x: 0.0,
            delta_y,
            precise: true,
            phase,
            point: Some(point),
        }
    }

    fn located() -> (NativePairing, HoverOracle, Instant) {
        let mut hover = HoverOracle::new();
        let now = Instant::now();
        for _ in 0..3 {
            hover.note_cursor((500.0, 500.0), now);
            hover.note_local((400.0, 300.0), now);
        }
        assert!(hover.calibrated());
        (NativePairing::new(), hover, now)
    }

    // tmux cannot report pixel positions 
    #[test]
    fn a_wheel_tick_pairs_the_gesture_without_any_geometry() {
        let mut pairing = NativePairing::new();
        let mut hover = HoverOracle::new();
        let now = Instant::now();

        pairing.ingest(
            vec![scroll(3.0, PHASE_BEGAN), scroll(5.0, 0)],
            1.0,
            now,
            &mut hover,
            PANE,
            PAD,
        );
        assert!(!hover.calibrated());
        assert!(
            pairing.take().1.is_empty(),
            "held until the terminal confirms the pane"
        );

        assert!(
            pairing.on_wheel_tick(None, now, &mut hover),
            "the tick rides the native stream"
        );
        assert_eq!(
            pairing.take().1,
            vec![(0.0, 3.0), (0.0, 5.0)],
            "the tick releases what was held"
        );

        pairing.ingest(vec![scroll(7.0, 0)], 1.0, now, &mut hover, PANE, PAD);
        assert_eq!(
            pairing.take().1,
            vec![(0.0, 7.0)],
            "and the rest of the gesture follows"
        );

        let later = now + STREAM_WINDOW * 2;
        pairing.ingest(vec![scroll(9.0, PHASE_BEGAN)], 1.0, later, &mut hover, PANE, PAD);
        assert!(
            pairing.take().1.is_empty(),
            "a later gesture waits for its own tick"
        );
    }

    #[test]
    fn located_pane_moves_on_the_first_pixel_of_every_flick_and_the_tick_keeps_it() {
        let (mut pairing, mut hover, now) = located();
        for flick in 0..4 {
            let start = now + STREAM_WINDOW * 2 * flick;
            pairing.ingest(
                vec![at(3.0, PHASE_BEGAN, (500.0, 500.0))],
                1.0,
                start,
                &mut hover,
                PANE,
                PAD,
            );
            assert_eq!(pairing.take().1, vec![(0.0, 3.0)], "flick {flick} waited for the tick");
            assert_eq!(pairing.take_marks(), vec![(0, Mark::Unconfirmed)]);
            assert!(pairing.on_wheel_tick(Some((400.0, 300.0)), start, &mut hover));
            assert_eq!(pairing.take_marks(), vec![(0, Mark::Confirmed)], "flick {flick} was not kept");
        }
    }

    #[test]
    fn scrolling_away_from_the_pane_delivers_nothing() {
        let (mut pairing, mut hover, now) = located();
        pairing.ingest(
            vec![
                at(3.0, PHASE_BEGAN, (1400.0, 500.0)),
                at(9.0, 0, (1400.0, 500.0)),
            ],
            1.0,
            now,
            &mut hover,
            PANE,
            PAD,
        );
        assert_eq!(pairing.take().1, Vec::<(f32, f32)>::new());
    }

    #[test]
    fn a_proven_gesture_keeps_flowing_until_the_pointer_moves_away() {
        let mut pairing = NativePairing::new();
        let mut hover = HoverOracle::new();
        let now = Instant::now();
        pairing.ingest(
            vec![at(1.0, PHASE_BEGAN, (500.0, 500.0))],
            1.0,
            now,
            &mut hover,
            PANE,
            PAD,
        );
        assert!(pairing.on_wheel_tick(Some((400.0, 300.0)), now, &mut hover));
        pairing.take();

        pairing.ingest(
            vec![at(2.0, PHASE_BEGAN, (500.0, 500.0))],
            1.0,
            now,
            &mut hover,
            PANE,
            PAD,
        );
        assert_eq!(pairing.take().1, vec![(0.0, 2.0)]);

        pairing.ingest(
            vec![at(4.0, PHASE_BEGAN, (1400.0, 900.0))],
            1.0,
            now,
            &mut hover,
            PANE,
            PAD,
        );
        assert_eq!(
            pairing.take().1,
            Vec::<(f32, f32)>::new(),
            "moving the pointer away voids the latch"
        );
    }

    #[test]
    fn undecided_scroll_is_capped_rather_than_unbounded() {
        let mut pairing = NativePairing::new();
        let mut hover = HoverOracle::new();
        let now = Instant::now();
        let deltas: Vec<_> = (0..200).map(|_| scroll(10.0, 0)).collect();
        pairing.ingest(deltas, 1.0, now, &mut hover, PANE, PAD);
        pairing.on_wheel_tick(Some((400.0, 300.0)), now, &mut hover);
        let total: f32 = pairing.take().1.iter().map(|(_, dy)| dy).sum();
        assert!(total <= HOLD_LIMIT, "flushed {total}px in one go");
    }

    #[test]
    fn an_unproven_gesture_stops_holding_after_the_window() {
        let mut pairing = NativePairing::new();
        let mut hover = HoverOracle::new();
        let start = Instant::now();
        pairing.ingest(
            vec![at(3.0, PHASE_BEGAN, (500.0, 500.0))],
            1.0,
            start,
            &mut hover,
            PANE,
            PAD,
        );
        let late = start + PAIR_WINDOW + Duration::from_millis(1);
        pairing.ingest(Vec::new(), 1.0, late, &mut hover, PANE, PAD);

        pairing.ingest(
            vec![at(2.0, 0, (500.0, 500.0))],
            1.0,
            late,
            &mut hover,
            PANE,
            PAD,
        );
        assert_eq!(
            pairing.take().1,
            Vec::<(f32, f32)>::new(),
            "absence was latched"
        );
    }

    #[test]
    fn ticks_stay_on_the_discrete_path_without_precise_native_deltas() {
        let mut pairing = NativePairing::new();
        let mut hover = HoverOracle::new();
        let now = Instant::now();
        assert!(
            !pairing.on_wheel_tick(Some((400.0, 300.0)), now, &mut hover),
            "nothing native arrived at all"
        );
        pairing.ingest(
            vec![NativeEvent::Scroll {
                delta_x: 0.0,
                delta_y: 5.0,
                precise: false,
                phase: PHASE_BEGAN,
                point: Some((500.0, 500.0)),
            }],
            1.0,
            now,
            &mut hover,
            PANE,
            PAD,
        );
        assert!(!pairing.on_wheel_tick(Some((400.0, 300.0)), now, &mut hover));
    }

    #[test]
    fn zoom_accumulates_multiplicatively_and_scale_applies_to_deltas() {
        let (mut pairing, mut hover, now) = located();
        pairing.ingest(
            vec![
                NativeEvent::Zoom {
                    magnification: 0.5,
                    point: None,
                },
                NativeEvent::Zoom {
                    magnification: 0.5,
                    point: None,
                },
                at(2.0, PHASE_BEGAN, (250.0, 250.0)),
            ],
            2.0,
            now,
            &mut hover,
            PANE,
            PAD,
        );
        pairing.on_wheel_tick(Some((400.0, 300.0)), now, &mut hover);
        let (zoom, scrolls) = pairing.take();
        assert_eq!(zoom, 2.25);
        assert_eq!(scrolls, vec![(0.0, 4.0)]);
        assert_eq!(pairing.take().0, 1.0);
    }

    const FRAME: Duration = Duration::from_millis(8);
    const PHASE_CHANGED: u32 = 4;
    const PHASE_ENDED: u32 = 8;
    const MOMENTUM: u32 = 0;
    const CELL: f32 = 36.0;
    const LEFT: (f32, f32) = (100.0, 200.0);
    const RIGHT: (f32, f32) = (920.0, 200.0);

    // `delivered` is where the engine's scroller ends up: unconfirmed steps are undone if rejected
    struct Instance {
        origin: (f32, f32),
        pairing: NativePairing,
        hover: HoverOracle,
        delivered: f32,
        unconfirmed_from: Option<f32>,
        first_delivery: Option<Instant>,
    }

    impl Instance {
        fn located_at(origin: (f32, f32), now: Instant) -> Self {
            let mut hover = HoverOracle::new();
            let cursor = (origin.0 + 400.0, origin.1 + 300.0);
            for _ in 0..3 {
                hover.note_cursor(cursor, now);
                hover.note_local((400.0, 300.0), now);
            }
            assert!(hover.calibrated());
            Self {
                origin,
                pairing: NativePairing::new(),
                hover,
                delivered: 0.0,
                unconfirmed_from: None,
                first_delivery: None,
            }
        }

        fn feed(&mut self, event: NativeEvent, now: Instant) {
            self.pairing
                .ingest(vec![event], 1.0, now, &mut self.hover, PANE, PAD);
            self.collect(now);
        }

        fn tick(&mut self, cursor: (f32, f32), now: Instant) -> bool {
            let local = (cursor.0 - self.origin.0, cursor.1 - self.origin.1);
            let swallowed = self.pairing.on_wheel_tick(Some(local), now, &mut self.hover);
            self.collect(now);
            swallowed
        }

        fn settle(&mut self, now: Instant) {
            self.pairing
                .ingest(Vec::new(), 1.0, now, &mut self.hover, PANE, PAD);
            self.collect(now);
        }

        fn collect(&mut self, now: Instant) {
            let steps = self.pairing.take().1;
            let mut apply = |steps: &[(f32, f32)], delivered: &mut f32| {
                let moved: f32 = steps.iter().map(|(_, dy)| dy).sum();
                if moved != 0.0 {
                    self.first_delivery.get_or_insert(now);
                }
                *delivered += moved;
            };
            let mut from = 0;
            for (at, mark) in self.pairing.take_marks() {
                apply(&steps[from..at], &mut self.delivered);
                from = at;
                match mark {
                    Mark::Unconfirmed => {
                        self.unconfirmed_from.get_or_insert(self.delivered);
                    }
                    Mark::Confirmed => self.unconfirmed_from = None,
                    Mark::Rejected => {
                        if let Some(start) = self.unconfirmed_from.take() {
                            self.delivered = start;
                        }
                    }
                }
            }
            apply(&steps[from..], &mut self.delivered);
        }
    }

    // Ghostty reports a wheel tick each time the pending precise distance reaches a cell
    #[derive(Default)]
    struct Terminal {
        pending: f32,
    }

    impl Terminal {
        fn scroll(&mut self, delta: f32) -> bool {
            self.pending += delta;
            if self.pending.abs() < CELL {
                return false;
            }
            self.pending %= CELL;
            true
        }
    }

    struct Step {
        delta: f32,
        phase: u32,
        cursor: (f32, f32),
    }

    fn flick(deltas: &[f32], cursor: (f32, f32)) -> Vec<Step> {
        deltas
            .iter()
            .enumerate()
            .map(|(i, &delta)| Step {
                delta,
                phase: match i {
                    0 => PHASE_BEGAN,
                    i if i + 1 == deltas.len() => PHASE_ENDED,
                    _ => PHASE_CHANGED,
                },
                cursor,
            })
            .collect()
    }

    fn momentum(deltas: &[f32], cursor: (f32, f32)) -> Vec<Step> {
        deltas
            .iter()
            .map(|&delta| Step {
                delta,
                phase: MOMENTUM,
                cursor,
            })
            .collect()
    }

    // every instance sees the whole native stream; only `target` gets the terminal's wheel reports
    fn play(
        steps: &[Step],
        start: Instant,
        instances: &mut [&mut Instance],
        terminal: &mut Terminal,
        target: impl Fn(&Step) -> usize,
        mut each: impl FnMut(&[&mut Instance]),
    ) -> Instant {
        let mut now = start;
        for step in steps {
            for instance in instances.iter_mut() {
                instance.feed(at(step.delta, step.phase, step.cursor), now);
            }
            if terminal.scroll(step.delta) {
                assert!(instances[target(step)].tick(step.cursor, now));
            }
            each(instances);
            now += FRAME;
        }
        now
    }

    fn total(steps: &[Step]) -> f32 {
        steps.iter().map(|step| step.delta).sum()
    }

    fn ramp(len: usize, peak: f32) -> Vec<f32> {
        (0..len)
            .map(|i| peak * (1.0 - (i as f32 / len as f32 - 0.5).abs() * 2.0).max(0.1))
            .collect()
    }

    #[test]
    fn a_hidden_tab_with_the_same_geometry_ends_every_gesture_where_it_started() {
        let start = Instant::now();
        let mut visible = Instance::located_at(LEFT, start);
        let mut hidden = Instance::located_at(LEFT, start);
        let mut terminal = Terminal::default();
        let cursor = (500.0, 500.0);

        let mut now = start;
        let mut input = 0.0;
        for gesture in 0..3 {
            let mut steps = flick(&ramp(30, 6.0 + gesture as f32 * 10.0), cursor);
            steps.extend(momentum(&[20.0, 14.0, 9.0, 5.0, 3.0, 1.0, 0.5], cursor));
            input += total(&steps);
            now = play(
                &steps,
                now,
                &mut [&mut visible, &mut hidden],
                &mut terminal,
                |_| 0,
                |_| {},
            );
            now += STREAM_WINDOW * 2;
            hidden.settle(now);
            assert_eq!(hidden.delivered, 0.0, "gesture {gesture} left the hidden tab scrolled");
        }
        assert!(
            (visible.delivered - input).abs() < 0.01,
            "the visible tab delivered {} of {input}",
            visible.delivered
        );
    }

    #[test]
    fn a_visible_split_under_the_pointer_scrolls_whether_or_not_it_has_focus() {
        let start = Instant::now();
        let mut focused = Instance::located_at(LEFT, start);
        let mut pointed = Instance::located_at(RIGHT, start);
        let mut terminal = Terminal::default();
        let steps = flick(&ramp(40, 8.0), (1300.0, 500.0));
        play(
            &steps,
            start,
            &mut [&mut focused, &mut pointed],
            &mut terminal,
            |_| 1,
            |_| {},
        );
        assert_eq!(pointed.delivered, total(&steps));
        assert_eq!(focused.delivered, 0.0);
    }

    #[test]
    fn the_pointer_moving_between_splits_between_gestures_moves_the_scroll_with_it() {
        let start = Instant::now();
        let mut left = Instance::located_at(LEFT, start);
        let mut right = Instance::located_at(RIGHT, start);
        let mut terminal = Terminal::default();

        let over_left = flick(&ramp(30, 8.0), (500.0, 500.0));
        let now = play(
            &over_left,
            start,
            &mut [&mut left, &mut right],
            &mut terminal,
            |_| 0,
            |_| {},
        );
        let over_right = flick(&ramp(30, 8.0), (1300.0, 500.0));
        play(
            &over_right,
            now + Duration::from_millis(40),
            &mut [&mut left, &mut right],
            &mut terminal,
            |_| 1,
            |_| {},
        );
        assert_eq!(left.delivered, total(&over_left));
        assert_eq!(right.delivered, total(&over_right));
    }

    // AppKit keeps sending a gesture to the view it started over, so the first split keeps its ticks
    #[test]
    fn the_pointer_crossing_into_another_split_mid_gesture_does_not_scroll_both() {
        let start = Instant::now();
        let mut left = Instance::located_at(LEFT, start);
        let mut right = Instance::located_at(RIGHT, start);
        let mut terminal = Terminal::default();

        let mut steps = flick(&ramp(60, 10.0), (500.0, 500.0));
        for (i, step) in steps.iter_mut().enumerate() {
            step.cursor = (500.0 + i as f32 * 20.0, 500.0);
        }
        assert!(steps.last().unwrap().cursor.0 > RIGHT.0);
        play(
            &steps,
            start,
            &mut [&mut left, &mut right],
            &mut terminal,
            |_| 0,
            |_| {},
        );
        right.settle(start + STREAM_WINDOW * 60);
        assert_eq!(left.delivered, total(&steps));
        assert_eq!(right.delivered, 0.0);
    }

    #[test]
    fn a_slow_start_whose_first_tick_comes_late_moves_at_once_and_keeps_all_of_it() {
        let start = Instant::now();
        let mut visible = Instance::located_at(LEFT, start);
        let mut hidden = Instance::located_at(LEFT, start);
        let mut terminal = Terminal {
            pending: -(CELL - 0.5),
        };
        let mut deltas = vec![0.5; 80];
        deltas.extend(ramp(20, 6.0));
        let steps = flick(&deltas, (500.0, 500.0));

        play(
            &steps,
            start,
            &mut [&mut visible, &mut hidden],
            &mut terminal,
            |_| 0,
            |_| {},
        );
        hidden.settle(start + STREAM_WINDOW * 60);
        assert_eq!(visible.first_delivery, Some(start));
        assert_eq!(visible.delivered, total(&steps));
        assert_eq!(hidden.delivered, 0.0);
    }

    #[test]
    fn a_fast_start_scrolls_at_once_and_a_late_tick_keeps_all_of_it() {
        let start = Instant::now();
        let mut pane = Instance::located_at(LEFT, start);
        let cursor = (500.0, 500.0);
        let mut now = start;
        for i in 0..18 {
            let phase = if i == 0 { PHASE_BEGAN } else { PHASE_CHANGED };
            pane.feed(at(40.0, phase, cursor), now);
            now += Duration::from_millis(4);
        }
        assert!(now - start <= CONFIRM_WINDOW);
        assert_eq!(pane.delivered, 720.0, "nothing waits for the tick or falls off a cap");
        assert!(pane.tick(cursor, now));
        pane.settle(now + STREAM_WINDOW * 2);
        assert_eq!(pane.delivered, 720.0);
    }

    #[test]
    fn a_pane_that_never_hears_a_tick_undoes_the_gesture_and_ignores_the_rest_of_it() {
        let start = Instant::now();
        let mut hidden = Instance::located_at(LEFT, start);
        let cursor = (500.0, 500.0);
        let mut now = start;
        hidden.feed(at(30.0, PHASE_BEGAN, cursor), now);
        for _ in 0..30 {
            now += FRAME;
            hidden.feed(at(30.0, PHASE_CHANGED, cursor), now);
        }
        assert!(hidden.pairing.rejected);
        assert_eq!(hidden.delivered, 0.0, "what it scrolled is undone");

        now += FRAME;
        hidden.feed(at(30.0, PHASE_CHANGED, cursor), now);
        assert_eq!(hidden.delivered, 0.0, "nothing moves once rejected");

        assert!(
            hidden.tick(cursor, now),
            "a tick is still proof the pointer is over this pane"
        );
        assert_eq!(hidden.delivered, 0.0, "what was dropped stays dropped");
        hidden.feed(at(5.0, PHASE_CHANGED, cursor), now + FRAME);
        assert_eq!(hidden.delivered, 5.0);

        hidden.feed(at(5.0, PHASE_BEGAN, cursor), now + STREAM_WINDOW * 2);
        assert!(!hidden.pairing.rejected, "the next gesture asks again");
    }

    #[test]
    fn a_short_unconfirmed_flick_is_undone_once_the_gesture_goes_quiet() {
        let start = Instant::now();
        let mut hidden = Instance::located_at(LEFT, start);
        let cursor = (500.0, 500.0);
        let mut now = start;
        for i in 0..5 {
            let phase = if i == 0 { PHASE_BEGAN } else { PHASE_CHANGED };
            hidden.feed(at(6.0, phase, cursor), now);
            now += FRAME;
        }
        let last = now - FRAME;
        assert_eq!(hidden.delivered, 30.0, "too short to be rejected mid-gesture");
        let due = hidden.pairing.settle_due().expect("a wake-up to settle the gesture");
        assert!(due > last + STREAM_WINDOW);
        hidden.settle(last + STREAM_WINDOW);
        assert_eq!(hidden.delivered, 30.0, "still inside the gesture");
        hidden.settle(due);
        assert_eq!(hidden.delivered, 0.0);
        assert_eq!(hidden.pairing.settle_due(), None);
    }

    #[test]
    fn a_new_gesture_undoes_an_unconfirmed_one_before_its_own_steps() {
        let start = Instant::now();
        let mut hidden = Instance::located_at(LEFT, start);
        let cursor = (500.0, 500.0);
        hidden.pairing.ingest(
            vec![at(10.0, PHASE_BEGAN, cursor), at(10.0, PHASE_CHANGED, cursor), at(5.0, PHASE_BEGAN, cursor)],
            1.0,
            start,
            &mut hidden.hover,
            PANE,
            PAD,
        );
        let steps = hidden.pairing.take().1;
        let marks = hidden.pairing.take_marks();
        assert_eq!(steps.len(), 3);
        assert_eq!(marks, vec![(0, Mark::Unconfirmed), (2, Mark::Rejected), (2, Mark::Unconfirmed)]);
    }

    #[test]
    fn a_confirmed_gesture_that_pauses_keeps_scrolling_when_it_resumes_short_of_a_line() {
        let start = Instant::now();
        let mut visible = Instance::located_at(LEFT, start);
        let mut hidden = Instance::located_at(LEFT, start);
        let mut terminal = Terminal::default();
        let cursor = (500.0, 500.0);
        let mut now = play(
            &flick(&[20.0, 20.0, 20.0, 20.0], cursor)[..3],
            start,
            &mut [&mut visible, &mut hidden],
            &mut terminal,
            |_| 0,
            |_| {},
        );
        let mut input = 60.0;
        for _ in 0..3 {
            now += STREAM_WINDOW * 3;
            visible.settle(now);
            hidden.settle(now);
            let burst: Vec<Step> = [4.0, 4.0, 4.0].iter().map(|&delta| Step { delta, phase: PHASE_CHANGED, cursor }).collect();
            input += total(&burst);
            now = play(&burst, now, &mut [&mut visible, &mut hidden], &mut terminal, |_| 0, |_| {});
        }
        now += STREAM_WINDOW * 3;
        visible.settle(now);
        hidden.settle(now);
        assert_eq!(visible.delivered, input, "bursts too short for a tick of their own are still this pane's gesture");
        assert_eq!(hidden.delivered, 0.0);
    }

    #[test]
    fn a_tick_delayed_inside_the_window_loses_nothing() {
        let start = Instant::now();
        let mut pane = Instance::located_at(LEFT, start);
        let cursor = (500.0, 500.0);
        let mut now = start;
        for i in 0..15 {
            let phase = if i == 0 { PHASE_BEGAN } else { PHASE_CHANGED };
            pane.feed(at(20.0, phase, cursor), now);
            now += Duration::from_millis(10);
        }
        assert!(!pane.pairing.rejected, "300px in 140ms is still waiting");
        assert!(pane.tick(cursor, now - Duration::from_millis(10)));
        assert_eq!(pane.delivered, 300.0);
    }

    #[test]
    fn momentum_after_the_finger_lifts_keeps_flowing_once_paired() {
        let start = Instant::now();
        let mut visible = Instance::located_at(LEFT, start);
        let mut hidden = Instance::located_at(LEFT, start);
        let mut terminal = Terminal::default();
        let cursor = (500.0, 500.0);
        let lift = flick(&ramp(20, 12.0), cursor);
        let now = play(
            &lift,
            start,
            &mut [&mut visible, &mut hidden],
            &mut terminal,
            |_| 0,
            |_| {},
        );
        let coast = momentum(&[30.0, 25.0, 18.0, 12.0, 8.0, 5.0, 3.0, 2.0, 1.0], cursor);
        let mut silent = Terminal { pending: -1000.0 };
        play(
            &coast,
            now + Duration::from_millis(30),
            &mut [&mut visible, &mut hidden],
            &mut silent,
            |_| 0,
            |_| {},
        );
        hidden.settle(start + STREAM_WINDOW * 60);
        assert_eq!(
            visible.delivered,
            total(&lift) + total(&coast),
            "momentum delivers even with no tick of its own"
        );
        assert_eq!(hidden.delivered, 0.0);
    }

    #[test]
    fn a_quick_reversal_mid_gesture_follows_the_finger() {
        let start = Instant::now();
        let mut visible = Instance::located_at(LEFT, start);
        let mut hidden = Instance::located_at(LEFT, start);
        let mut terminal = Terminal::default();
        let mut deltas: Vec<f32> = vec![8.0; 12];
        deltas.extend(vec![-10.0; 15]);
        let steps = flick(&deltas, (500.0, 500.0));
        play(
            &steps,
            start,
            &mut [&mut visible, &mut hidden],
            &mut terminal,
            |_| 0,
            |_| {},
        );
        hidden.settle(start + STREAM_WINDOW * 60);
        assert_eq!(visible.delivered, total(&steps));
        assert!(visible.delivered < 0.0);
        assert_eq!(hidden.delivered, 0.0);

        let mut jitter = Instance::located_at(LEFT, start);
        let mut terminal = Terminal::default();
        let steps = flick(&[3.0, -3.0, 3.0, -3.0, 3.0, -3.0], (500.0, 500.0));
        let now = play(&steps, start, &mut [&mut jitter], &mut terminal, |_| 0, |_| {});
        jitter.settle(now + STREAM_WINDOW * 2);
        assert_eq!(
            jitter.delivered, 0.0,
            "the terminal never scrolled, so neither does the pane"
        );
    }

    #[test]
    fn mouse_wheel_notches_stay_on_the_terminal_path_for_every_pane() {
        let start = Instant::now();
        let mut visible = Instance::located_at(LEFT, start);
        let mut hidden = Instance::located_at(LEFT, start);
        let notch = NativeEvent::Scroll {
            delta_x: 0.0,
            delta_y: 3.0,
            precise: false,
            phase: 0,
            point: Some((500.0, 500.0)),
        };
        visible.feed(notch, start);
        hidden.feed(notch, start);
        assert!(
            !visible.tick((500.0, 500.0), start),
            "the terminal's own tick is the scroll"
        );
        assert_eq!(visible.delivered, 0.0);
        assert_eq!(hidden.delivered, 0.0);
    }

    #[test]
    fn an_unlocated_pane_holds_past_the_confirm_window_until_its_tick() {
        let mut pairing = NativePairing::new();
        let mut hover = HoverOracle::new();
        let start = Instant::now();
        pairing.ingest(
            vec![scroll(30.0, PHASE_BEGAN)],
            1.0,
            start,
            &mut hover,
            PANE,
            PAD,
        );
        let mut now = start;
        for _ in 0..9 {
            now += Duration::from_millis(20);
            pairing.ingest(vec![scroll(30.0, 0)], 1.0, now, &mut hover, PANE, PAD);
        }
        assert!(now - start > CONFIRM_WINDOW && now - start < PAIR_WINDOW);
        assert!(pairing.take().1.is_empty());
        assert!(pairing.on_wheel_tick(None, now, &mut hover));
        let released: f32 = pairing.take().1.iter().map(|(_, dy)| dy).sum();
        assert_eq!(released, 300.0);
    }

    #[test]
    fn a_moved_pane_recalibrates_from_its_tick_and_is_confirmed_again_once_located() {
        let start = Instant::now();
        let mut pane = Instance::located_at(LEFT, start);
        let cursor = (500.0, 500.0);
        pane.feed(at(10.0, PHASE_BEGAN, cursor), start);
        pane.feed(at(10.0, PHASE_CHANGED, cursor), start + FRAME);
        assert_eq!(pane.delivered, 20.0);

        pane.origin = (100.0, 260.0);
        assert!(pane.tick(cursor, start + FRAME));
        assert!(!pane.hover.calibrated(), "the tick disagreed with the old rect");
        assert_eq!(pane.delivered, 20.0);

        let later = start + STREAM_WINDOW * 2;
        pane.feed(at(4.0, PHASE_BEGAN, cursor), later);
        assert_eq!(
            pane.delivered, 24.0,
            "unlocated but latched by the tick, so it delivers at once as before"
        );

        let later = later + STREAM_WINDOW * 2;
        for _ in 0..3 {
            pane.hover.note_cursor(cursor, later);
            pane.hover.note_local((400.0, 240.0), later);
        }
        assert!(pane.hover.calibrated());
        pane.feed(at(4.0, PHASE_BEGAN, cursor), later);
        assert_eq!(pane.delivered, 28.0, "located again, so it moves before its tick");
        assert!(pane.tick(cursor, later));
        assert_eq!(pane.delivered, 28.0);

        pane.hover.invalidate();
        let later = later + STREAM_WINDOW * 2;
        pane.feed(at(6.0, PHASE_BEGAN, cursor), later);
        assert_eq!(pane.delivered, 28.0, "a resize forgets the rect and holds");
        assert!(pane.tick(cursor, later));
        assert_eq!(pane.delivered, 34.0);
    }

    #[test]
    fn the_first_movement_does_not_wait_for_the_terminals_first_tick() {
        for (name, deltas) in [
            ("gentle", ramp(40, 4.0)),
            ("normal", ramp(30, 12.0)),
            ("fast", ramp(20, 40.0)),
        ] {
            let start = Instant::now();
            let mut pane = Instance::located_at(LEFT, start);
            let mut terminal = Terminal::default();
            let mut ticked = None;
            let steps = flick(&deltas, (500.0, 500.0));
            let mut now = start;
            for step in &steps {
                pane.feed(at(step.delta, step.phase, step.cursor), now);
                if terminal.scroll(step.delta) {
                    ticked.get_or_insert(now);
                    pane.tick(step.cursor, now);
                }
                now += FRAME;
            }
            pane.settle(now + STREAM_WINDOW * 2);
            assert!(ticked.is_some(), "{name} never ticked");
            assert_eq!(pane.first_delivery, Some(start), "{name} waited for its tick");
            assert_eq!(pane.delivered, total(&steps), "{name} lost distance");
        }
    }
}
