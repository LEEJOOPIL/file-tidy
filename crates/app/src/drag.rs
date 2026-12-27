//! 창으로 끌어온 파일의 이벤트를 Tauri보다 먼저 받는다.
//!
//! Tauri는 놓은 경로마다 파일인지 묻고 실제 경로를 찾아 허용 목록에 넣는다. Windows에서는 둘 다
//! 파일의 핸들을 여는데, 이 앱은 정리 대상 파일의 핸들을 열지 않는다. Tauri에 끄는 설정이 없어
//! 이벤트가 Tauri에 닿기 전에 가로챈다. 그래서 경로가 든 Tauri의 이벤트도 화면에 가지 않는다.
//!
//! @cc:careful `tauri_runtime_wry`의 `Plugin`과 `App::wry_plugin`은 안정된 API가 아니다. tauri를
//! 올릴 때는 끌어다 놓기가 여전히 `drag_event`의 두 메시지로만 오는지 확인하고,
//! `tauri-runtime-wry`도 tauri가 쓰는 버전에 맞춘다. 버전이 갈리면 형이 달라 빌드되지 않는다.

use tauri::{AppHandle, DragDropEvent, EventLoopMessage, Manager, PhysicalPosition, WebviewEvent};
use tauri_runtime_wry::{
    Context, EventLoopIterationContext, Message, Plugin, PluginBuilder, SynthesizedWindowEvent,
    WebContextStore,
    tao::{
        event::Event,
        event_loop::{ControlFlow, EventLoopProxy, EventLoopWindowTarget},
    },
};

use crate::{drops::Spot, state::AppState};

/// `App::wry_plugin`에 등록한다.
pub struct DragPlugin(pub AppHandle);

impl PluginBuilder<EventLoopMessage> for DragPlugin {
    type Plugin = Self;

    fn build(self, _: Context<EventLoopMessage>) -> Self {
        self
    }
}

impl Plugin<EventLoopMessage> for DragPlugin {
    /// `true`를 돌려주면 Tauri는 그 이벤트를 모른다. 다른 이벤트까지 막으면 창을 닫을 때 묻지
    /// 못하므로 끌어다 놓기만 막는다. 이벤트 루프 안이므로 오래 걸리는 일을 하지 않는다.
    fn on_event(
        &mut self,
        event: &Event<'_, Message<EventLoopMessage>>,
        _: &EventLoopWindowTarget<Message<EventLoopMessage>>,
        _: &EventLoopProxy<Message<EventLoopMessage>>,
        _: &mut ControlFlow,
        _: EventLoopIterationContext<'_, EventLoopMessage>,
        _: &WebContextStore,
    ) -> bool {
        let Some(event) = drag_event(event) else {
            return false;
        };
        on_drag(&self.0, event);
        true
    }
}

/// 끌어다 놓기면 그 내용. 창이 하나뿐이라 어느 창인지는 보지 않는다.
fn drag_event(event: &Event<'_, Message<EventLoopMessage>>) -> Option<DragDropEvent> {
    let Event::UserEvent(message) = event else {
        return None;
    };
    match message {
        Message::SynthesizedWindowEvent(_, SynthesizedWindowEvent::DragDrop(event)) => {
            Some(event.clone())
        }
        // 창 하나에 웹뷰를 여럿 둘 때만 온다. 지금은 오지 않지만 오면 똑같이 파일을 연다.
        Message::WebviewEvent(_, _, event) => match event.clone().into() {
            WebviewEvent::DragDrop(event) => Some(event),
            _ => None,
        },
        _ => None,
    }
}

/// 파일을 창 위로 끌거나 놓았다. 경로는 프로그램에만 두고 화면에는 자리만 알린다.
fn on_drag(app: &AppHandle, event: DragDropEvent) {
    let drops = &app.state::<AppState>().drops;
    let spot = |at: PhysicalPosition<f64>| {
        let window = app.get_webview_window("main")?;
        let size = window.inner_size().ok()?;
        let scale = window.scale_factor().ok()?;
        // macOS는 이름과 달리 물리 픽셀이 아니라 배율을 곱하지 않은 값을 준다.
        let in_points = cfg!(target_os = "macos");
        Spot::new((at.x, at.y), (size.width, size.height), scale, in_points)
    };
    match event {
        DragDropEvent::Enter { position, .. } | DragDropEvent::Over { position } => {
            if let Some(at) = spot(position) {
                drops.over(at);
            }
        }
        DragDropEvent::Drop { paths, position } => match spot(position) {
            Some(at) => drops.drop(at, paths),
            None => drops.leave(),
        },
        // 나갔거나 아직 모르는 이벤트면 강조를 지운다.
        _ => drops.leave(),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tauri_runtime_wry::WindowMessage;

    use super::*;

    fn window_event(event: SynthesizedWindowEvent) -> Event<'static, Message<EventLoopMessage>> {
        Event::UserEvent(Message::SynthesizedWindowEvent(0.into(), event))
    }

    /// 하나라도 지나가면 Tauri가 경로를 화면에 알리거나 파일을 연다.
    #[test]
    fn every_drag_event_is_caught() {
        let position = PhysicalPosition::new(3.0, 4.0);
        let paths = vec![PathBuf::from("a.txt")];
        for event in [
            DragDropEvent::Enter {
                paths: paths.clone(),
                position,
            },
            DragDropEvent::Over { position },
            DragDropEvent::Drop { paths, position },
            DragDropEvent::Leave,
        ] {
            let expected = format!("{event:?}");
            let caught = drag_event(&window_event(SynthesizedWindowEvent::DragDrop(event)));
            assert_eq!(caught.map(|event| format!("{event:?}")), Some(expected));
        }
    }

    /// 다른 이벤트는 그대로 Tauri에 간다.
    #[test]
    fn other_events_pass() {
        for event in [
            window_event(SynthesizedWindowEvent::Focused(true)),
            Event::UserEvent(Message::Window(0.into(), WindowMessage::Close)),
            Event::UserEvent(Message::RequestExit(0)),
            Event::UserEvent(Message::Task(Box::new(|| {}))),
            Event::MainEventsCleared,
            Event::LoopDestroyed,
        ] {
            assert!(drag_event(&event).is_none());
        }
    }
}
