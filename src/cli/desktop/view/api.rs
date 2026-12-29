use super::{Desktop, icon};
use crate::cli::providers::{PROVIDERS, provider};
use flash::profile::Auth;
use maud::{Markup, html};

impl Desktop {
    pub(super) fn api_form(&self) -> Markup {
        let current = self.profile.as_ref().filter(|p| p.auth() != Auth::ChatGpt);
        let selected = current.map(|p| provider(&p.config().base_url)).unwrap_or(1);
        let preset = &PROVIDERS[selected];
        let url = current.map_or(preset.url, |p| p.config().base_url.as_str());
        let model = current.map_or(preset.model, |p| p.config().model.as_str());
        let reuse = current.is_some_and(|p| p.auth() != Auth::None);
        html! {
            h2 #dialog-title {"连接模型"}
            form #api autocomplete="off" {
                label for="service" {"服务"}
                select #service {
                    @for index in [1,0,2,3] {
                        @let entry=&PROVIDERS[index];
                        option selected[index==selected] data-url=(entry.url) data-model=(entry.model) data-fixed=(index<2) {
                            (entry.title) " · " (entry.hint)
                        }
                    }
                }
                label for="address" {"API 地址"}
                input #address type="text" readonly[selected<2] value=(url) data-saved=(if reuse {url} else {""}) placeholder="https://…/v1" spellcheck="false";
                label for="api-key" {"API Key" small {"本地服务可以留空"}}
                input #api-key type="password" autocomplete="off" autocapitalize="off" spellcheck="false" placeholder=(if reuse {"留空可沿用此地址的密钥"} else {"输入密钥"}) ;
                label for="model" {"模型 ID"}
                .model-line {
                    input #model type="text" value=(model) placeholder="输入 ID 或获取模型" spellcheck="false";
                    button.secondary data-do="discover" type="button" {(icon("model")) "获取模型"}
                    button.secondary data-do="stop" type="button" {"停止获取"}
                }
                select #catalog aria-label="可选模型" hidden {}
                label.toggle {input #structured type="checkbox" checked[current.is_some_and(|p|p.config().structured)]; "使用 JSON Schema 调用工具"}
                label.toggle {input #temporary type="checkbox" checked[current.is_some_and(|p|p.auth()==Auth::Session)]; "新密钥仅本次使用" small {"否则存入钥匙串"}}
                .actions {
                    button.secondary type="button" data-do="settings" {"返回"}
                    button.primary type="button" data-do="connect" {"使用此模型"}
                }
            }
        }
    }
}
