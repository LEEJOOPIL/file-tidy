//! 창에 끌어다 놓은 파일. 경로는 여기에 잠깐 두고, 화면에는 자리와 한 번만 쓰는 번호만
//! 알린다. 화면이 자리로 폴더를 정해 번호를 돌려주면 그 경로의 파일을 넣는다.
//!
//! Tauri의 끌어다 놓기 이벤트에는 경로가 들어 있어 화면이 듣게 하지 않는다. 권한을 열지
//! 않아도 되는 `Channel`로 따로 알린다.

use std::{
    mem,
    path::PathBuf,
    sync::{Mutex, MutexGuard},
};

use serde::Serialize;
use tauri::ipc::Channel;

use crate::state::lock;

/// 창 안쪽에서의 자리. 왼쪽 위가 0, 오른쪽 아래가 1이다. 화면이 자기 크기를 곱하면 논리
/// 픽셀이 된다. Windows의 글자 크기 설정은 창의 배율에는 없고 화면에만 있을 수 있어서, 배율로
/// 나눈 값을 보내면 다른 줄을 가리킬 수 있다.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Spot {
    x: f64,
    y: f64,
}

impl Spot {
    /// `at`은 창 안쪽 기준의 자리, `size`는 창 안쪽의 크기(물리 픽셀)다. Windows는 자리도 물리
    /// 픽셀로 주지만 macOS는 배율을 곱하지 않은 값(`in_points`)으로 준다.
    pub fn new(at: (f64, f64), size: (u32, u32), scale: f64, in_points: bool) -> Option<Self> {
        let scale = if in_points { scale } else { 1.0 };
        let share = |at: f64, size: u32| {
            let share = at * scale / f64::from(size);
            share.is_finite().then(|| share.clamp(0.0, 1.0))
        };
        Some(Self {
            x: share(at.0, size.0)?,
            y: share(at.1, size.1)?,
        })
    }
}

/// 화면에 알리는 것. 경로는 없다.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Dragged {
    Over { at: Spot },
    Leave,
    Drop { at: Spot, ticket: u64 },
}

/// 놓은 파일의 경로와 그 번호.
#[derive(Default)]
pub struct Drops(Mutex<Held>);

#[derive(Default)]
struct Held {
    page: Option<Channel<Dragged>>,
    /// 마지막으로 알린 자리.
    last: Option<Spot>,
    ticket: u64,
    paths: Option<Vec<PathBuf>>,
}

impl Drops {
    /// 이제부터 `page`에 알린다. 새로고침한 화면은 옛 번호를 모르므로 경로도 버린다.
    pub fn watch(&self, page: Channel<Dragged>) {
        let mut held = lock(&self.0);
        let old = held.page.replace(page);
        held.last = None;
        held.paths = None;
        // 채널은 버릴 때도 화면에 알리므로 잠금부터 푼다.
        mem::drop(held);
        mem::drop(old);
    }

    /// 움직이지 않아도 계속 불리므로 같은 자리는 한 번만 알린다.
    pub fn over(&self, at: Spot) {
        let mut held = lock(&self.0);
        if held.last.replace(at) != Some(at) {
            tell(held.page.clone(), Dragged::Over { at }, held);
        }
    }

    pub fn leave(&self) {
        let mut held = lock(&self.0);
        held.last = None;
        tell(held.page.clone(), Dragged::Leave, held);
    }

    /// 경로를 보관하고 화면에 자리와 번호를 알린다. 앞서 보관한 것은 버린다.
    pub fn drop(&self, at: Spot, paths: Vec<PathBuf>) {
        let mut held = lock(&self.0);
        held.last = None;
        held.ticket += 1;
        held.paths = Some(paths);
        let ticket = held.ticket;
        if !tell(held.page.clone(), Dragged::Drop { at, ticket }, held) {
            self.take(ticket);
        }
    }

    /// 보관한 경로를 꺼낸다. 번호는 한 번만 쓸 수 있다.
    pub fn take(&self, ticket: u64) -> Option<Vec<PathBuf>> {
        let mut held = lock(&self.0);
        if held.ticket != ticket {
            return None;
        }
        held.paths.take()
    }

    pub fn forget(&self) {
        lock(&self.0).paths = None;
    }
}

/// 화면에 알린다. 알리는 동안 화면이 명령을 불러도 기다리지 않게 잠금부터 푼다.
fn tell(page: Option<Channel<Dragged>>, what: Dragged, held: MutexGuard<'_, Held>) -> bool {
    mem::drop(held);
    page.is_some_and(|page| page.send(what).is_ok())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use serde_json::{Value, json};
    use tauri::ipc::InvokeResponseBody;

    use super::*;

    /// 화면이 받은 것을 모은다.
    fn page() -> (Channel<Dragged>, Arc<Mutex<Vec<Value>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = seen.clone();
        let channel = Channel::new(move |body| {
            let InvokeResponseBody::Json(text) = body else {
                panic!("JSON이 아니다");
            };
            lock(&kept).push(serde_json::from_str(&text).unwrap());
            Ok(())
        });
        (channel, seen)
    }

    fn spot(x: f64, y: f64) -> Spot {
        Spot { x, y }
    }

    fn paths(name: &str) -> Vec<PathBuf> {
        vec![PathBuf::from(name)]
    }

    /// 배율이 달라도 화면에서 같은 곳을 가리킨다.
    #[test]
    fn spot_is_the_same_at_every_scale() {
        // 960x640 창의 (240, 480)은 배율마다 물리 픽셀이 다르다.
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0] {
            let size = ((960.0 * scale) as u32, (640.0 * scale) as u32);
            let physical = (240.0 * scale, 480.0 * scale);
            let expected = Some(spot(0.25, 0.75));
            assert_eq!(Spot::new(physical, size, scale, false), expected, "{scale}");
            // macOS는 배율과 상관없는 값을 준다.
            assert_eq!(
                Spot::new((240.0, 480.0), size, scale, true),
                expected,
                "{scale}"
            );
        }
        // 창 가장자리에서는 조금 벗어난 값이 올 수 있다.
        let edge = Spot::new((-1.0, 641.0), (960, 640), 1.0, false);
        assert_eq!(edge, Some(spot(0.0, 1.0)));
        // 최소화한 창처럼 크기가 없으면 자리도 없다.
        assert_eq!(Spot::new((0.0, 0.0), (0, 0), 1.0, false), None);
        assert_eq!(Spot::new((1.0, 1.0), (0, 0), 1.0, false), None);
    }

    /// 화면이 받는 것은 이것뿐이고 경로는 없다.
    #[test]
    fn page_gets_the_spot_and_a_number_but_no_path() {
        let drops = Drops::default();
        let (channel, seen) = page();
        drops.watch(channel);
        drops.over(spot(0.25, 0.5));
        drops.leave();
        drops.drop(spot(0.5, 0.75), paths("/비밀/a.txt"));
        assert_eq!(
            *lock(&seen),
            [
                json!({ "kind": "over", "at": { "x": 0.25, "y": 0.5 } }),
                json!({ "kind": "leave" }),
                json!({ "kind": "drop", "at": { "x": 0.5, "y": 0.75 }, "ticket": 1 }),
            ]
        );
    }

    #[test]
    fn same_spot_is_told_once() {
        let drops = Drops::default();
        let (channel, seen) = page();
        drops.watch(channel);
        for _ in 0..3 {
            drops.over(spot(0.25, 0.5));
        }
        assert_eq!(lock(&seen).len(), 1);
        drops.over(spot(0.25, 0.6));
        assert_eq!(lock(&seen).len(), 2);
        // 나갔다 같은 자리로 다시 들어오면 알린다.
        drops.leave();
        drops.over(spot(0.25, 0.6));
        assert_eq!(lock(&seen).len(), 4);
    }

    #[test]
    fn number_is_used_only_once() {
        let drops = Drops::default();
        drops.watch(page().0);
        drops.drop(spot(0.0, 0.0), paths("a"));
        assert_eq!(drops.take(2), None);
        assert_eq!(drops.take(1), Some(paths("a")));
        assert_eq!(drops.take(1), None);

        // 새로 놓으면 앞의 것은 버린다. 옛 번호가 새 경로를 꺼내지도, 버리지도 않는다.
        drops.drop(spot(0.0, 0.0), paths("b"));
        drops.drop(spot(0.0, 0.0), paths("c"));
        assert_eq!(drops.take(2), None);
        assert_eq!(drops.take(3), Some(paths("c")));

        drops.drop(spot(0.0, 0.0), paths("d"));
        drops.forget();
        assert_eq!(drops.take(4), None);
        // 새로고침한 화면은 옛 번호를 모른다.
        drops.drop(spot(0.0, 0.0), paths("e"));
        drops.watch(page().0);
        assert_eq!(drops.take(5), None);
    }

    /// 알릴 화면이 없으면 경로를 보관하지 않는다.
    #[test]
    fn nothing_is_kept_without_a_page() {
        let drops = Drops::default();
        drops.drop(spot(0.0, 0.0), paths("a"));
        assert_eq!(drops.take(1), None);
        drops.watch(Channel::new(|_| Err(tauri::Error::WebviewNotFound)));
        drops.drop(spot(0.0, 0.0), paths("b"));
        assert_eq!(drops.take(2), None);
    }
}
