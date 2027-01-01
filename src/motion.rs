//! Material 3 Expressive motion: springs that overshoot a little and settle,
//! for values on the dock and for popups arriving.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowRect, KillTimer, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetTimer, SetWindowPos,
};

/// How stiff a spring is, and how damped: below 1 it overshoots.
#[derive(Clone, Copy)]
pub struct Spring {
    pub stiffness: f32,
    pub damping: f32,
}

/// Small things that answer the pointer.
pub const FAST: Spring = Spring {
    stiffness: 800.0,
    damping: 0.7,
};
/// Things that travel.
pub const SPATIAL: Spring = Spring {
    stiffness: 380.0,
    damping: 0.75,
};

impl Spring {
    /// Moves a value and its velocity on by `elapsed` seconds. Says whether it
    /// is still moving; once settled it rests exactly on the target.
    pub fn step(
        self,
        value: &mut f32,
        velocity: &mut f32,
        target: f32,
        elapsed: f32,
        tolerance: f32,
    ) -> bool {
        // A stalled frame must not fling it; small steps keep it stable.
        let mut left = elapsed.min(0.05);
        let friction = 2.0 * self.damping * self.stiffness.sqrt();
        while left > 0.0 {
            let step = left.min(1.0 / 240.0);
            *velocity += (self.stiffness * (target - *value) - friction * *velocity) * step;
            *value += *velocity * step;
            left -= step;
        }
        if (*value - target).abs() < tolerance && velocity.abs() < tolerance * 20.0 {
            (*value, *velocity) = (target, 0.0);
            return false;
        }
        true
    }

    /// How far from 0 to 1 a spring released at time zero has come.
    pub fn at(self, seconds: f32) -> f32 {
        let natural = self.stiffness.sqrt();
        let damped = natural * (1.0 - self.damping * self.damping).sqrt();
        let (sine, cosine) = (damped * seconds).sin_cos();
        1.0 - (-self.damping * natural * seconds).exp()
            * (cosine + self.damping * natural / damped * sine)
    }
}

static REDUCED: AtomicBool = AtomicBool::new(false);

pub fn set_reduced(reduced: bool) {
    REDUCED.store(reduced, Ordering::Relaxed);
}

const TIMER: usize = 0x5350;
const ARRIVE_SECONDS: f32 = 0.45;

#[derive(Clone, Copy)]
struct Arrival {
    since: Instant,
    x: i32,
    y: i32,
    travel: i32,
    /// Where it was last put, to notice someone else moving it.
    last: i32,
}

thread_local! {
    static ARRIVING: RefCell<HashMap<isize, Arrival>> = RefCell::new(HashMap::new());
}

/// Springs a popup that has just been shown into the place it was given, from a
/// little towards the screen's edge.
pub fn spring_in(hwnd: HWND) {
    if REDUCED.load(Ordering::Relaxed) {
        return;
    }
    let mut area = RECT::default();
    let mut monitor = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        if GetWindowRect(hwnd, &mut area).is_err()
            || !GetMonitorInfoW(
                MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            )
            .as_bool()
        {
            return;
        }
        let low = area.top + area.bottom > monitor.rcMonitor.top + monitor.rcMonitor.bottom;
        let reach = 22 * GetDpiForWindow(hwnd).max(96) as i32 / 96;
        let travel = if low { reach } else { -reach };
        let arrival = Arrival {
            since: Instant::now(),
            x: area.left,
            y: area.top,
            travel,
            last: area.top + travel,
        };
        if !place(hwnd, arrival.x, arrival.last) {
            return;
        }
        ARRIVING.with_borrow_mut(|all| all.insert(hwnd.0 as isize, arrival));
        SetTimer(Some(hwnd), TIMER, 10, Some(arrive));
    }
}

fn place(hwnd: HWND, x: i32, y: i32) -> bool {
    unsafe {
        SetWindowPos(
            hwnd,
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        )
        .is_ok()
    }
}

unsafe extern "system" fn arrive(hwnd: HWND, _: u32, _: usize, _: u32) {
    let key = hwnd.0 as isize;
    let arrival = ARRIVING.with_borrow(|all| all.get(&key).copied());
    let mut area = RECT::default();
    let ours = arrival.filter(|arrival| {
        unsafe { GetWindowRect(hwnd, &mut area) }.is_ok()
            && (area.left, area.top) == (arrival.x, arrival.last)
    });
    let mut done = true;
    if let Some(mut arrival) = ours {
        let seconds = arrival.since.elapsed().as_secs_f32();
        done = seconds >= ARRIVE_SECONDS;
        let gone = if done { 1.0 } else { SPATIAL.at(seconds) };
        arrival.last = arrival.y + (arrival.travel as f32 * (1.0 - gone)).round() as i32;
        place(hwnd, arrival.x, arrival.last);
        ARRIVING.with_borrow_mut(|all| all.insert(key, arrival));
    }
    if done {
        ARRIVING.with_borrow_mut(|all| all.remove(&key));
        unsafe {
            let _ = KillTimer(Some(hwnd), TIMER);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spring_overshoots_a_little_and_settles() {
        let (mut value, mut velocity, mut peak) = (0.0, 0.0, 0.0f32);
        let mut frames = 0;
        while SPATIAL.step(&mut value, &mut velocity, 1.0, 0.016, 0.004) {
            peak = peak.max(value);
            frames += 1;
            assert!(frames < 100);
        }
        assert_eq!(value, 1.0);
        assert!(peak > 1.005 && peak < 1.1);
        assert!((SPATIAL.at(ARRIVE_SECONDS) - 1.0).abs() < 0.01);
    }
}
