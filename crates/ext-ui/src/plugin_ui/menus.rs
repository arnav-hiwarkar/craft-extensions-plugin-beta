use craft_ext_core::ui::menu::{MenuItem, MenuPlace};
use egui::Ui;

fn button(ui: &mut Ui, item: &MenuItem) -> bool {
    let b = egui::Button::new(&item.label);
    let b = match &item.shortcut {
        Some(s) => b.shortcut_text(s.to_string()),
        None => b,
    };
    ui.add(b).clicked()
}

fn level(ui: &mut Ui, items: &[(&[String], &MenuItem)]) -> Option<String> {
    let mut chosen = None;
    let mut submenus: Vec<&String> = Vec::new();
    for (rest, item) in items {
        match rest.split_first() {
            None => {
                if button(ui, item) {
                    chosen = Some(item.command.clone());
                }
            }
            Some((head, _)) if !submenus.contains(&head) => submenus.push(head),
            Some(_) => {}
        }
    }
    for head in submenus {
        let inner: Vec<(&[String], &MenuItem)> =
            items.iter().filter_map(|(rest, item)| rest.split_first().filter(|(h, _)| *h == head).map(|(_, tail)| (tail, *item))).collect();
        if let Some(c) = ui.menu_button(head.as_str(), |ui| level(ui, &inner)).inner.flatten() {
            chosen = Some(c);
        }
    }
    chosen
}

pub fn app_menu(ui: &mut Ui, top: &str, items: &[MenuItem]) -> Option<String> {
    let under: Vec<(&[String], &MenuItem)> = items
        .iter()
        .filter_map(|item| match &item.place {
            MenuPlace::App(path) => path.split_first().filter(|(h, _)| h.as_str() == top).map(|(_, rest)| (rest, item)),
            MenuPlace::Context(_) => None,
        })
        .collect();
    level(ui, &under)
}

pub fn context_menu(ui: &mut Ui, target: &str, items: &[MenuItem]) -> Option<String> {
    let mut chosen = None;
    for item in items.iter().filter(|i| matches!(&i.place, MenuPlace::Context(t) if t == target)) {
        if button(ui, item) {
            chosen = Some(item.command.clone());
        }
    }
    chosen
}
