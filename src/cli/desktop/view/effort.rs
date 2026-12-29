use super::{Desktop, Markup, html, icon};
use crate::cli::providers::{effort_index, effort_label, effort_note};
use flash::model::codex::ModelOption;

// Normalize bar height to this model's own list. No fixed maximum or assumed IDs.
fn bars(index: usize, total: usize) -> Markup {
    let columns = total.min(8);
    let filled = ((index + 1) * columns).div_ceil(total);
    html! {
        svg class="bars" viewBox="0 0 24 20" aria-hidden="true" {
            @for i in 0..columns {
                @let h = 5 + (i + 1) * 14 / columns;
                rect x=(i * 24 / columns) y=(20 - h) rx="1" width=(24 / columns - 1) height=(h)
                    opacity=(if i < filled {"1"} else {"0.2"}) {}
            }
        }
    }
}

impl Desktop {
    pub(super) fn selected_effort(&self) -> Option<&str> {
        self.profile
            .as_ref()?
            .config()
            .reasoning_effort
            .as_ref()
            .map(effort_label)
    }

    pub(super) fn model_list(&self) -> Markup {
        html! {
            h2 #dialog-title {"选择 ChatGPT 模型"}
            p {"来自你的 OpenAI 账号"}
            .options.choices {
                @for model in &self.catalog {
                    @let active = self.managed() && Some(model.id.as_str()) == self.model();
                    button.option data-do="select" data-value=(model.id) aria-pressed=(active) {
                        (icon("model")) span.cut {(model.id)}
                        @if !model.efforts.is_empty() {
                            small {(model.efforts.len()) " 档"}
                        }
                        (icon(if active {"check"} else {"right"}))
                    }
                }
            }
        }
    }

    pub(super) fn effort_picker(&self, model: &ModelOption) -> Markup {
        let selected = effort_index(model, self.profile.as_ref());
        let levels = model
            .efforts
            .iter()
            .filter(|e| effort_note(e).is_none())
            .count();
        let mut ranks = 0..levels;
        html! {
            button.bare.previous data-do="backToModels" title="返回模型列表" {
                (icon("back")) span.cut {(model.id)}
            }
            h2 #dialog-title {"推理强度"}
            .options.choices.levels {
                button.option data-do="chooseEffort" data-value="" aria-pressed=(selected == 0) {
                    (icon("gauge")) "模型默认"
                    @if let Some(default) = &model.default_effort {
                        small {"当前为" (effort_label(default))}
                    }
                    @if selected == 0 { (icon("check")) }
                }
                @for (i, value) in model.efforts.iter().enumerate() {
                    button.option data-do="chooseEffort" data-value=(value.as_str()) title=(value.as_str()) aria-pressed=(selected == i + 1) {
                        @if let Some(note) = effort_note(value) {
                            (icon("team")) span.cut {(effort_label(value))} small {(note)}
                        } @else if let Some(rank) = ranks.next() {
                            (bars(rank, levels))
                            span.cut {(effort_label(value))}
                        }
                        @if selected == i + 1 { (icon("check")) }
                    }
                }
            }
            small.effort-note {
                @if model.efforts.is_empty() { "此模型只提供默认推理强度。" }
                @else { "从下一条消息生效。更高强度通常需要更多时间。" }
            }
        }
    }
}
