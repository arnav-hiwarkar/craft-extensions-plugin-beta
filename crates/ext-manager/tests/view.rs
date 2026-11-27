use craft_ext_manager::fake::FakeBackend;
use craft_ext_manager::ui::{Theme, show};
use craft_ext_manager::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

#[test]
fn installed_tab_renders_the_plugin_name() {
    let mut store =
        FakeBackend { plugins: vec![FakeBackend::plugin(FakeBackend::card("acme.grain", "Film Grain", "1.0.0"))], ..FakeBackend::default() };
    let mut model = Model::new(Scope::App { id: "effectcraft".to_string(), version: "1.0.0".to_string() });
    model.apply_sync(&mut store, Action::Refresh);
    let theme = Theme::dark();
    let words = |w: Word| w.english().to_string();
    let mut harness = Harness::new_ui(|ui| {
        show(&mut model, ui, &theme, &words);
    });
    harness.run();
    harness.get_by_label("Film Grain");
    harness.get_by_label("Turn on");
}
