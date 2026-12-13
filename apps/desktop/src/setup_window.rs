//! Moonframe's shell size is static. Use its per-window GPUI view to resize
//! only on entering and leaving the welcome screen, never on a redraw.
use moonframe::{
    Data, HostView, Messenger, ViewInit,
    gpui_kit::{
        AnyWindowHandle, App, Context, IntoElement, Pixels, Render, Size, Window, div, px, size,
    },
};

pub(crate) struct SetupWindow {
    handle: AnyWindowHandle,
    messenger: Messenger,
}

impl SetupWindow {
    pub(crate) fn new(init: &ViewInit, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let view = Self {
            handle: window.window_handle(),
            messenger: init.messenger(),
        };
        view.fit(init.props(), window, cx);
        view
    }

    fn fit(&self, props: &Data, window: &mut Window, cx: &App) {
        let restoring = props.get("restore");
        if restoring.is_some() {
            self.messenger
                .send(Data::map([("restored_window", true.into())]));
        }
        if window.is_fullscreen() || window.is_maximized() {
            return;
        }
        let current = window.viewport_size();
        let target = if props.get("welcome").and_then(Data::as_bool) == Some(true) {
            // Moonframe remembers the last frame on quit. Keep the original
            // size in the shell as well, in case setup spans two launches.
            self.messenger.send(Data::map([(
                "before_welcome",
                Data::map([
                    ("width", Data::Number(f32::from(current.width).into())),
                    ("height", Data::Number(f32::from(current.height).into())),
                ]),
            )]));
            size(px(640.), px(460.))
        } else if let Some(saved) = restoring.and_then(saved_size) {
            saved
        } else {
            return;
        };
        let available = window
            .display(cx)
            .map(|display| display.visible_bounds().size);
        let target = available.map_or(target, |maximum| target.min(&maximum));
        if target != current {
            window.resize(target);
        }
    }
}

fn saved_size(value: &Data) -> Option<Size<Pixels>> {
    let width = value.get("width")?.as_f64()?;
    let height = value.get("height")?.as_f64()?;
    (width.is_finite() && height.is_finite() && width >= 640. && height >= 400.)
        .then(|| size(px(width as f32), px(height as f32)))
}

impl HostView for SetupWindow {
    fn set_props(&mut self, props: &Data, cx: &mut Context<Self>) {
        let handle = self.handle;
        let view = cx.weak_entity();
        let props = props.clone();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                let _ = view.update(cx, |view, cx| view.fit(&props, window, cx));
            });
        });
    }
}

impl Render for SetupWindow {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

#[cfg(test)]
mod tests {
    use {
        crate::setup_window::saved_size,
        moonframe::{
            Data,
            gpui_kit::{px, size},
        },
    };

    #[test]
    fn native_onboarding_restores_only_valid_shell_sizes() {
        let frame = |w, h| Data::map([("width", Data::Number(w)), ("height", Data::Number(h))]);
        assert_eq!(
            saved_size(&frame(900., 680.)),
            Some(size(px(900.), px(680.)))
        );
        assert_eq!(
            saved_size(&frame(640., 400.)),
            Some(size(px(640.), px(400.)))
        );
        for bad in [
            Data::Nil,
            frame(0., 680.),
            frame(800., 399.),
            frame(f64::NAN, 600.),
            frame(900., f64::INFINITY),
        ] {
            assert!(saved_size(&bad).is_none());
        }
    }
}
