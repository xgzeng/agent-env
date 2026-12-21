//! Display labels are never used to locate a file or populate the clipboard.
use std::path::Path;

use nsh_base::button;
use nsh_core::prelude::*;

use crate::ui;

fn compact(path: &Path, project: Option<&Path>, home: Option<&Path>) -> String {
    let label = if let Some(relative) = project.and_then(|root| path.strip_prefix(root).ok()) {
        if relative.as_os_str().is_empty() {
            return ".".to_owned();
        }
        relative.to_owned()
    } else if let Some(relative) = home.and_then(|root| path.strip_prefix(root).ok()) {
        if relative.as_os_str().is_empty() {
            return "~".to_owned();
        }
        Path::new("~").join(relative)
    } else {
        path.to_owned()
    };
    let displayed = label.to_string_lossy();
    if displayed.chars().count() <= 44 {
        return displayed.into_owned();
    }
    // Keep whole components, including the filename even when it exceeds the budget.
    let Some(name) = label.file_name() else {
        return displayed.into_owned();
    };
    let mut short = if label.is_absolute() {
        Path::new("/").join("…")
    } else if label.starts_with("~") {
        Path::new("~").join("…")
    } else {
        Path::new("…").to_owned()
    };
    if let Some(parent) = label.parent().and_then(Path::file_name)
        && parent != "~"
        && parent.to_string_lossy().chars().count() + name.to_string_lossy().chars().count() <= 39
    {
        short.push(parent);
    }
    short.push(name);
    short.display().to_string()
}

fn folder_label(path: &Path) -> String {
    // Never put a complete absolute destination in a confirmation summary.
    let Some(name) = path.file_name() else {
        return "Filesystem root".into();
    };
    let mut label = Path::new("…").to_owned();
    if let Some(parent) = path.parent().and_then(Path::file_name) {
        label.push(parent);
    }
    label.push(name);
    label.display().to_string()
}

fn action<F: Fn() + 'static>(
    label: &'static str,
    context: &str,
    full: &str,
    on_press: F,
) -> impl IntoElement + use<F> {
    button()
        .app_class(ui::PRESSABLE)
        .accessibility_label(format!("{label} {context}"))
        .accessibility_description(full.to_owned())
        .tooltip(ui::styled_tooltip(full.to_owned()))
        .flex_shrink_0()
        .rounded_md()
        .px_2()
        .h_7()
        .justify_center()
        .on_press(on_press)
        .child(text(label).text_size(px(12.0)).text_color(ui::primary))
}

pub(crate) fn row(context: &str, path: &Path, project: Option<&Path>) -> impl IntoElement + use<> {
    let label = compact(path, project, std::env::home_dir().as_deref());
    path_control(context, path, label)
}

pub(crate) fn chosen_folder(path: &Path) -> impl IntoElement + use<> {
    path_control("project folder", path, folder_label(path))
}

fn path_control(context: &str, path: &Path, label: String) -> impl IntoElement + use<> {
    let full = path.display().to_string();
    let source = path.to_owned();
    let target = path.to_owned();
    let notice = signal("");
    let copy = action("Copy", context, &full, move || {
        let Some(value) = source.to_str().map(str::to_owned) else {
            notice.set("This path cannot be copied as text.");
            return;
        };
        spawn(async move {
            notice.set(match set_clipboard_text(value).await {
                ClipboardWrite::Failed => "Clipboard unavailable. Try again.",
                ClipboardWrite::Requested => "Copy requested",
                ClipboardWrite::Written => "Copied",
            });
        });
    });
    let reveal = action("Reveal", context, &full, move || {
        let target = target.clone();
        spawn(async move {
            notice.set(if reveal_path(target).await.is_ok() {
                ""
            } else {
                "Cannot reveal this item. Check that it exists or copy the path."
            });
        });
    });
    view()
        .min_w_0()
        .child(
            view()
                .flex_row()
                .items_center()
                .gap_1()
                .child(
                    view()
                        .flex_1()
                        .min_w_0()
                        .tooltip(ui::styled_tooltip(full.clone()))
                        .child(
                            text(label)
                                .accessibility_description(full)
                                .number_of_lines(1u32)
                                .text_overflow(nsh_core::EllipsizeMode::Middle)
                                .text_size(px(12.5))
                                .text_color(ui::muted_foreground),
                        ),
                )
                .child(copy)
                .child(reveal),
        )
        .child(dynamic(move || {
            let message = notice.get();
            if message.is_empty() {
                view().into_element()
            } else {
                text(message)
                    .text_size(px(11.5))
                    .text_color(ui::muted_foreground)
                    .into_element()
            }
        }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abbreviates_only_complete_prefixes_and_prefers_the_project() {
        let home = Some(Path::new("/home/al"));
        let project = Some(Path::new("/home/al/app"));
        let display = |s: &str| compact(Path::new(s), project, home);
        assert_eq!(
            display("/home/al/app/.agents/skills/日本語"),
            ".agents/skills/日本語"
        );
        assert_eq!(display("/home/al/apple/test"), "~/apple/test");
        assert_eq!(display("/home/alice/app"), "/home/alice/app");
        assert_eq!(display("/home/al/app"), ".");
        assert_eq!(display("/home/al"), "~");
    }

    #[test]
    fn shortens_long_paths_without_losing_the_last_component() {
        let long = "長".repeat(65);
        let path = Path::new("/srv").join(&long).join("東京/report.md");
        assert_eq!(compact(&path, None, None), "/…/東京/report.md");
        assert_eq!(
            compact(&path, None, Some(Path::new("/srv"))),
            "~/…/東京/report.md"
        );
        assert_eq!(
            compact(&path, Some(Path::new("/srv")), None),
            "…/東京/report.md"
        );
        assert_eq!(compact(&path.join(&long), None, None), format!("/…/{long}"));
    }

    #[test]
    fn folder_labels_distinguish_same_named_projects_without_absolute_paths() {
        assert_eq!(folder_label(Path::new("/tmp/a/demo")), "…/a/demo");
        assert_eq!(folder_label(Path::new("/tmp/b/demo")), "…/b/demo");
        assert_eq!(folder_label(Path::new("/demo")), "…/demo");
    }
}
