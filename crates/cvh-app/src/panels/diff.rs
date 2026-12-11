use super::{
    PanelContext,
    diff_rows::{Kind, Line, Split, rows},
    project_git::{self, ImageSides},
    result, toolbar,
};
use cvh_core::data::TaskGitDiff;
use gpui::{
    App, ClipboardItem, Context, Div, Image, ImageFormat, ObjectFit, Render,
    UniformListScrollHandle, Window, div, img, prelude::*, px, rgb, uniform_list,
};
use gpui_component::{ActiveTheme, Sizable, button::Button};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DiffTarget {
    Project,
    Task(String),
}

pub struct DiffPanel {
    core: PanelContext,
    target: DiffTarget,
    report: Option<TaskGitDiff>,
    selected: Option<usize>,
    unified: Arc<Vec<Line>>,
    split: Arc<Vec<Split>>,
    side_by_side: bool,
    scroll: UniformListScrollHandle,
    busy: bool,
    error: Option<String>,
    image: Option<Result<ImageSides, String>>,
    image_pending: bool,
    image_epoch: u64,
}

impl DiffPanel {
    pub fn new(core: PanelContext, target: DiffTarget, cx: &mut Context<Self>) -> Self {
        let mut panel = Self {
            core,
            target,
            report: None,
            selected: None,
            unified: Arc::default(),
            split: Arc::default(),
            side_by_side: false,
            scroll: UniformListScrollHandle::new(),
            busy: false,
            error: None,
            image: None,
            image_pending: false,
            image_epoch: 0,
        };
        panel.refresh(cx);
        panel
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.error = None;
        let target = self.target.clone();
        let job = self.core.run(move |service, root| async move {
            match target {
                DiffTarget::Project => project_git::load(&root).await,
                DiffTarget::Task(id) => service.get_task_git_diff(id).await,
            }
        });
        cx.spawn(async move |view, cx| {
            let value = result(job).await;
            let _ = view.update(cx, |this, cx| {
                this.busy = false;
                match value {
                    Ok(report) => {
                        let previous = this.selected_file().map(|path| path.to_owned());
                        let next = previous
                            .and_then(|path| report.files.iter().position(|f| f.path == path));
                        let has_files = !report.files.is_empty();
                        this.report = Some(report);
                        this.selected = None;
                        this.image = None;
                        this.image_epoch += 1;
                        this.image_pending = false;
                        if let Some(index) = next.or_else(|| has_files.then_some(0)) {
                            this.select_file(index);
                        }
                    }
                    Err(err) => this.error = Some(err),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn selected_file(&self) -> Option<&str> {
        self.file().map(|file| file.path.as_str())
    }

    fn file(&self) -> Option<&cvh_core::data::DiffFile> {
        self.report.as_ref()?.files.get(self.selected?)
    }

    fn select_file(&mut self, index: usize) {
        if let Some(file) = self.report.as_ref().and_then(|r| r.files.get(index)) {
            let (unified, split) = rows(&file.patch);
            self.unified = Arc::new(unified);
            self.split = Arc::new(split);
            self.selected = Some(index);
            self.scroll = UniformListScrollHandle::new();
            self.image = None;
            self.image_pending = false;
            self.image_epoch += 1;
        }
    }

    fn load_image(&mut self, cx: &mut Context<Self>) {
        if self.image_pending {
            return;
        }
        let Some(path) = self.selected_file().map(str::to_owned) else {
            return;
        };
        let Some(format) = image_format(&path) else {
            return;
        };
        let target = self.target.clone();
        self.image_pending = true;
        self.image = None;
        let epoch = self.image_epoch;
        let job = self.core.run(move |service, root| async move {
            match target {
                DiffTarget::Project => project_git::images(&root, &path, format).await,
                DiffTarget::Task(id) => {
                    let images = service.get_task_image_diff(id, path).await?;
                    Ok((
                        task_image(format, images.previous_data_url)?,
                        task_image(format, images.current_data_url)?,
                    ))
                }
            }
        });
        cx.spawn(async move |view, cx| {
            let value = result(job).await;
            let _ = view.update(cx, |this, cx| {
                if this.image_epoch == epoch {
                    this.image_pending = false;
                    this.image = Some(value);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
}

fn image_format(path: &str) -> Option<ImageFormat> {
    match std::path::Path::new(path)
        .extension()?
        .to_str()?
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => Some(ImageFormat::Png),
        "jpg" | "jpeg" => Some(ImageFormat::Jpeg),
        "webp" => Some(ImageFormat::Webp),
        "gif" => Some(ImageFormat::Gif),
        "svg" => Some(ImageFormat::Svg),
        "bmp" => Some(ImageFormat::Bmp),
        "tif" | "tiff" => Some(ImageFormat::Tiff),
        _ => None,
    }
}

// The task command returns web-compatible data URLs; translate the payload to
// GPUI's in-memory image type without writing files or fetching anything.
fn task_image(format: ImageFormat, url: Option<String>) -> Result<Option<Arc<Image>>, String> {
    let Some(url) = url else {
        return Ok(None);
    };
    let Some((prefix, encoded)) = url.split_once(',') else {
        return Err("Invalid Git image payload.".into());
    };
    if !prefix.starts_with("data:") || !prefix.ends_with(";base64") || encoded.len() % 4 != 0 {
        return Err("Invalid Git image payload.".into());
    }
    if encoded.len() > project_git::IMAGE_LIMIT.div_ceil(3) as usize * 4 {
        return Err("Image exceeds the 16 MiB preview limit.".into());
    }
    let mut bytes = Vec::with_capacity(encoded.len() / 4 * 3);
    let chunks = encoded.as_bytes().chunks_exact(4);
    let total = chunks.len();
    for (i, chunk) in chunks.enumerate() {
        let mut n = [0u8; 4];
        let mut pads = 0;
        for (j, b) in chunk.iter().copied().enumerate() {
            n[j] = match b {
                b'=' if j >= 2 && i + 1 == total => {
                    pads += 1;
                    0
                }
                _ if pads != 0 => return Err("Invalid Git image payload.".into()),
                b'A'..=b'Z' => b - b'A',
                b'a'..=b'z' => b - b'a' + 26,
                b'0'..=b'9' => b - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => return Err("Invalid Git image payload.".into()),
            };
        }
        bytes.push((n[0] << 2) | (n[1] >> 4));
        if pads < 2 {
            bytes.push((n[1] << 4) | (n[2] >> 2));
        }
        if pads == 0 {
            bytes.push((n[2] << 6) | n[3]);
        }
    }
    Ok(Some(Arc::new(Image::from_bytes(format, bytes))))
}

fn line_cell(line: Option<&Line>, old: bool, new: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let mut cell = div()
        .flex()
        .flex_1()
        .min_w_0()
        .h(px(22.))
        .items_center()
        .overflow_hidden()
        .text_xs()
        .font_family("JetBrains Mono");
    let Some(line) = line else {
        return cell.bg(theme.muted);
    };
    let (background, glyph) = match line.kind {
        Kind::Add => (gpui::Hsla::from(rgb(0x26a269)).opacity(0.18), "+"),
        Kind::Delete => (gpui::Hsla::from(rgb(0xe14955)).opacity(0.18), "−"),
        Kind::Header => (theme.muted, ""),
        Kind::Context => (theme.background, " "),
    };
    let number = |value: Option<usize>| {
        div()
            .flex_none()
            .w(px(47.))
            .text_right()
            .pr_2()
            .text_color(theme.muted_foreground)
            .child(value.map(|n| n.to_string()).unwrap_or_default())
    };
    cell = cell
        .bg(background)
        .text_color(theme.foreground)
        .when(old, |el| el.child(number(line.old)))
        .when(new, |el| el.child(number(line.new)));
    cell.child(div().flex_none().w(px(14.)).child(glyph))
        .child(div().whitespace_nowrap().child(line.text.clone()))
}

fn image_pane(label: &'static str, image: Option<&Arc<Image>>) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .items_center()
        .gap_2()
        .p_2()
        .child(label)
        .map(|pane| match image {
            Some(image) => pane.child(
                img(image.clone())
                    .w_full()
                    .h(px(330.))
                    .object_fit(ObjectFit::Contain),
            ),
            None => pane.child("No image on this side"),
        })
}

impl Render for DiffPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let split_mode = self.side_by_side;
        let (mut header, mut files) = (
            toolbar(),
            div()
                .id("diff-files")
                .w(px(250.))
                .flex_none()
                .min_h_0()
                .overflow_y_scroll()
                .border_r_1()
                .border_color(cx.theme().border),
        );
        let title = match &self.target {
            DiffTarget::Project => "Project changes",
            DiffTarget::Task(_) => "Task changes",
        };
        header = header
            .child(div().font_weight(gpui::FontWeight::SEMIBOLD).child(title))
            .child(
                Button::new("diff-refresh")
                    .small()
                    .label("Refresh")
                    .loading(self.busy)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .child(
                Button::new("diff-mode")
                    .small()
                    .label(if split_mode {
                        "Switch to unified"
                    } else {
                        "Switch to split"
                    })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.side_by_side = !this.side_by_side;
                        this.image = None;
                        this.image_pending = false;
                        this.image_epoch += 1;
                        this.scroll = UniformListScrollHandle::new();
                        cx.notify();
                    })),
            );
        if let Some(report) = &self.report {
            header = header.child(format!(
                "{}  ·  {} files  ·  +{} −{}",
                report.branch,
                report.files.len(),
                report.total_additions,
                report.total_deletions
            ));
            for (i, file) in report.files.iter().enumerate() {
                let selected = self.selected == Some(i);
                files = files.child(
                    div()
                        .id(("diff-file", i))
                        .px_2()
                        .py_1()
                        .cursor_pointer()
                        .when(selected, |el| el.bg(cx.theme().accent))
                        .hover(|el| el.bg(cx.theme().muted))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.select_file(i);
                            cx.notify();
                        }))
                        .child(div().truncate().child(file.path.clone()))
                        .child(
                            div()
                                .text_xs()
                                .text_color(cx.theme().muted_foreground)
                                .child(format!(
                                    "{}   +{} −{}",
                                    file.status, file.additions, file.deletions
                                )),
                        ),
                );
            }
        }
        let mut content = div().flex().flex_col().flex_1().min_h_0().min_w_0();
        if let Some(path) = self.selected_file() {
            let previewable = image_format(path).is_some();
            content = content.child(
                toolbar()
                    .p_2()
                    .child(div().truncate().child(path.to_owned()))
                    .when(!self.unified.is_empty(), |el| {
                        el.child(
                            Button::new("diff-copy")
                                .small()
                                .label("Copy patch")
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(file) = this.file() {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            file.patch.clone(),
                                        ));
                                    }
                                })),
                        )
                    })
                    .when(previewable, |el| {
                        el.child(
                            Button::new("diff-image")
                                .small()
                                .label("Preview image")
                                .loading(self.image_pending)
                                .on_click(cx.listener(|this, _, _, cx| this.load_image(cx))),
                        )
                    }),
            );
            if let Some(images) = &self.image {
                content = content.child(match images {
                    Ok((previous, current)) => div()
                        .flex()
                        .w_full()
                        .child(image_pane("Before", previous.as_ref()))
                        .child(image_pane("After", current.as_ref())),
                    Err(err) => div().p_2().child(err.clone()),
                });
            } else if self.unified.is_empty() {
                content = content.child(div().p_2().child("No text patch for this file."));
            } else {
                let unified = self.unified.clone();
                let split = self.split.clone();
                let count = if split_mode {
                    split.len()
                } else {
                    unified.len()
                };
                content = content.child(
                    uniform_list("diff-rows", count, move |range, _, cx| {
                        range
                            .map(|i| {
                                if !split_mode {
                                    return line_cell(unified.get(i), true, true, cx);
                                }
                                match &split[i] {
                                    Split::Both(line) => line_cell(Some(line), false, false, cx),
                                    Split::Pair(left, right) => div()
                                        .flex()
                                        .w_full()
                                        .h(px(22.))
                                        .child(line_cell(left.as_ref(), true, false, cx))
                                        .child(
                                            line_cell(right.as_ref(), false, true, cx)
                                                .border_l_1()
                                                .border_color(cx.theme().border),
                                        ),
                                }
                            })
                            .collect()
                    })
                    .track_scroll(self.scroll.clone())
                    .flex_1()
                    .min_h_0(),
                );
            }
        } else {
            let status = if self.busy {
                "Reading Git changes…"
            } else if self.error.is_some() {
                "No changes loaded."
            } else {
                "No changed files."
            };
            content = content.child(div().p_3().child(status));
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(header.p_2().border_b_1().border_color(cx.theme().border))
            .when_some(self.error.clone(), |el, message| {
                el.child(div().p_2().text_color(cx.theme().danger).child(message))
            })
            .child(div().flex().flex_1().min_h_0().child(files).child(content))
    }
}
