use gpui_kit::{Context, IntoElement, ParentElement as _, Render, TestAppContext, Window, div};

struct Tiny;

impl Render for Tiny {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child("x")
    }
}

#[gpui_kit::test]
fn minimal_view_renders(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
    });
    let (_v, _cx) = cx.add_window_view(|_, _| Tiny);
}
