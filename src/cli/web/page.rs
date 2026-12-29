use flash::{
    diff::FileDiff,
    review::{Review, Step, Summary},
    run::Mode,
};
use maud::{DOCTYPE, Markup, PreEscaped, html};

fn shell(project: &str, runs: &[Summary], body: Markup) -> Markup {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                meta name="color-scheme" content="light dark";
                title { (project) " · Flash review" }
                style {(PreEscaped(include_str!("style.css")))}
            }
            body{
                header {
                    nav.wrap {
                        a.brand href="?" {
                            svg viewBox="0 0 32 32" width="29" height="29" aria-hidden="true"{
                                rect width="32" height="32" rx="9" fill="currentColor"{}
                                path d="M18.8 4 7 18h8.3L13 28l12-15h-8.4z" fill="var(--bolt)"{}
                            }
                            "Flash"
                        }
                        span.slash{"/"}
                        span.repo{(project)}
                        span.local{"Local review"}
                        @if !runs.is_empty(){
                            details.switch{
                                summary{"Runs" span.count{(runs.len())} span.caret{"⌄"}}
                                div.menu{
                                    @for run in runs{
                                        a href=(format!("?id={}",run.id)){
                                            span{(run.goal)}
                                            small{(run.id) " · " (run.status)}
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
                main.wrap{ (body) }
            }
        }
    }
}

pub(super) fn empty(project: &str) -> Markup {
    shell(
        project,
        &[],
        html! {section.hero{p.meta{"NO RUNS"}h1{"Start with a failing test."}
        p{"Run " code{"flash demo"} " in this checkout. Then " a href="?"{"refresh this page"} "."}}},
    )
}

fn url(id: &str, at: Option<usize>, tab: &str) -> String {
    let mut link = format!("?id={id}&tab={tab}");
    if let Some(seq) = at {
        link.push_str(&format!("&at={seq}"));
    }
    link
}

fn range_url(id: &str, at: Option<usize>, tab: &str, from: Option<usize>) -> String {
    let mut link = url(id, at, tab);
    if let Some(from) = from
        && at.is_none_or(|end| end >= from)
    {
        link.push_str(&format!("&from={from}"));
    }
    link
}

fn tag(status: &str) -> Markup {
    let (text, style) = match status {
        "verified" => ("Verified", "pass"),
        "answered" => ("Answered", ""),
        "uninspected" => ("No repository read", "warn"),
        "no_changes" => ("No changes", "warn"),
        "applied" => ("Applied", "pass"),
        "unverified" => ("Unverified", "warn"),
        "paused" => ("Paused", "warn"),
        "check_pending" => ("Check pending", "warn"),
        "publishing" => ("Publishing", "warn"),
        _ => ("Open", ""),
    };
    html! {span class=(format!("badge {style}")){(text)}}
}

fn kind(s: &Summary) -> &'static str {
    match s.mode {
        Mode::Demo => "Offline demo",
        Mode::Ask => "Question",
        Mode::Verify if s.parent.as_ref().is_some_and(|p| p.recaptured) => {
            "Fresh checkout verification"
        }
        Mode::Verify => "Verification",
        Mode::Propose => "Proposal",
    }
}

pub(super) fn view(
    project: &str,
    review: &Review,
    latest: Option<&Review>,
    runs: &[Summary],
    tab: Option<&str>,
    from: Option<usize>,
) -> Markup {
    let s = &review.run;
    let history = latest.unwrap_or(review);
    let at = latest.map(|_| s.seq);
    let checks = review
        .steps
        .iter()
        .filter(|e| e.kind == "check")
        .collect::<Vec<_>>();
    let independent = runs
        .iter()
        .filter(|run| {
            run.mode == Mode::Verify
                && run.tree == s.tree
                && run.parent.as_ref().is_some_and(|p| p.id == s.id)
        })
        .collect::<Vec<_>>();
    let failed = independent.iter().any(|run| run.passed == Some(false));
    let command = match s.status {
        "applied" => Some("undo"),
        "verified" | "unverified" if !failed => Some("apply"),
        _ => None,
    };
    let tab = match tab {
        Some("checks") => "checks",
        Some("history") => "history",
        _ => "changes",
    };
    let link = |tab| range_url(&s.id, at, tab, from);
    shell(
        project,
        runs,
        html! {
            section.hero{
                div.meta{
                    (tag(s.status))
                    span{(kind(s))}
                    span.mono{(s.id)}
                    @if let Some(parent)=&s.parent {
                        a href=(url(&parent.id,Some(parent.seq),"changes")){"From " (parent.id)}
                    }
                }
                h1{(s.goal)}
                @if let Some(answer)=&s.answer{
                    @if answer.len()>500{
                        details.answer{summary{"Model response"} p{(answer)}}
                    }@else{p.answer{(answer)}}
                }
                @if let Some(reason)=&s.paused{p.problem{(reason)}}
                @if !independent.is_empty(){
                    div.past.warning[failed]{
                        span{"Recent independent checks on this snapshot"}
                        @for run in independent {
                            a href=(url(&run.id,None,"checks")){
                                (match run.passed {
                                    Some(true) => "Passed",
                                    Some(false) => "Failed",
                                    None => "Pending",
                                })
                                " · " (run.id)
                            }
                        }
                    }
                }
                @if let Some(start)=from{
                    div.past {
                        span{"Comparing #" (start) " → #" (s.seq)}
                        a href=(url(&s.id,at,"changes")){"View full patch"}
                    }
                } @else if at.is_some(){
                    div.past{
                        span{"Viewing event " (s.seq) " of " (history.run.seq)}
                        @if s.seq<history.run.seq && s.tree!=history.run.tree{
                            a href=(range_url(&s.id,None,"changes",at)){"Compare with latest"}
                        }
                        a href=(url(&s.id,None,tab)){"Back to latest →"}
                    }
                }
            }
            div.layout{
                section.work{
                    nav.tabs{
                        @for (key,label,n) in [("changes","Changes",review.files.len()),("checks","Checks",checks.len()),("history","History",s.seq)]{
                            a.selected[tab==key] href=(link(key)){(label) span.count{(n)}}
                        }
                        @if !review.files.is_empty(){
                            a.download href=(format!("{}&patch=true",link("changes"))) download {"↓ Patch"}
                        }
                    }
                    @match tab{
                        "checks"=>{
                            @if checks.is_empty(){p.muted{"No completed checks at this point."}}
                            @for check in checks.iter().rev(){(event(check,true))}
                        }
                        "history"=>{@for step in &review.steps{(event(step,false))}}
                        _=>{
                            @if review.files.is_empty(){
                                p.muted{"No file changes in this revision."}
                            }
                            @for file in &review.files{(file_diff(file))}
                            @if !checks.is_empty(){
                                div.section_title{h2{"Verification"}a href=(link("checks")){"View output →"}}
                                @for check in checks{(event(check,false))}
                            }
                        }
                    }
                }
                aside{
                    h2{"Revisions"}
                    div.rail{
                        @for step in &history.steps {
                            @if matches!(step.kind.as_str(),"start"|"edit"|"edit_line"|"create"|"delete"|"check") {
                                (revision(&s.id,step,at,from))
                            }
                        }
                        a.point.active[at.is_none()] href=(range_url(&s.id,None,"changes",from)){span{"Latest"} small{(&history.run.tree[..8])}}
                    }
                    div.facts{
                        h2{"Run details"}
                        dl{
                            dt{"Model"} dd{(s.model)}
                            dt{"Requests"} dd{(s.requests) " / " (s.budget)}
                            dt{"Tool calls"} dd{(s.tools)}
                            @if s.reported>0{
                                dt{"Input tokens"} dd{(s.usage.prompt_tokens)}
                                dt{"Output tokens"} dd{(s.usage.completion_tokens)}
                                dt{"Cache hits"} dd{(s.usage.cached_tokens)}
                            }
                            @if let Some(passed)=s.initial_passed{
                                dt{"Initial check"} dd{(if passed { "Passed" } else { "Failed" })}
                            }
                            dt{"Snapshot"} dd.mono{(&s.tree[..8])}
                            @if !s.allow_write.is_empty(){dt{"May edit"} dd.mono{(s.allow_write.join(", "))}}
                            @if s.skipped>0{dt{"Skipped paths"} dd{(s.skipped)}}
                        }
                    }
                    @if let Some(plan)=&s.plan{
                        h2{"Plan"}
                        @for line in plan.lines(){
                            p.item.done[line.starts_with("[x]")]{(line.trim_start_matches("[x] ").trim_start_matches("[ ] "))}
                        }
                    }
                    @if let Some(command) = command
                        && matches!(s.mode,Mode::Propose|Mode::Verify)
                        && s.base!=s.tree && at.is_none() && from.is_none(){
                        h2{"In your terminal"}
                        code.command{"flash " (command) " " (s.id)}
                    }
                }
            }
        },
    )
}

fn revision(id: &str, step: &Step, at: Option<usize>, from: Option<usize>) -> Markup {
    let label = match step.kind.as_str() {
        "start" => "Starting point".to_owned(),
        "check" => {
            if step.ok == Some(true) {
                "Check passed".into()
            } else {
                "Check failed".into()
            }
        }
        "edit" | "edit_line" => format!("Edit {}", step.title),
        "create" => format!("Create {}", step.title),
        _ => format!("Delete {}", step.title),
    };
    html! {
        a.point.active[at==Some(step.seq)].pass[step.ok==Some(true) && step.kind=="check"].fail[step.ok==Some(false)] href=(range_url(id,Some(step.seq),"changes",from)){
            span{(label)} small{"#" (step.seq)}
        }
    }
}

fn event(step: &Step, open: bool) -> Markup {
    let status = match step.ok {
        Some(true) => "Passed",
        Some(false) => "Failed",
        None => "",
    };
    html! {
        details.event open[open] {
            summary{
                @if step.kind=="check"{
                    span.badge.pass[step.ok==Some(true)].fail[step.ok==Some(false)]{(status)}
                } @else {
                    small{"#" (step.seq)}
                    strong.fail[step.ok==Some(false)]{(step.kind)}
                }
                span.title{(step.title)}
                @if let Some(ms)=step.elapsed_ms{small{(ms)" ms"}}
                span.caret{"⌄"}
            }
            @if !step.detail.is_empty(){pre{(step.detail)}}@else if let Some(tree)=&step.tree{pre{"Snapshot " (tree)}}@else{pre{"Event " (step.seq)}}
        }
    }
}

fn file_diff(file: &FileDiff) -> Markup {
    let mut numbers = None;
    html! {
        details.file open{
            summary{span.caret{"⌄"} span.title{(file.path)} span.added{"+" (file.added)} span.removed{"−" (file.removed)}}
            div.scroll{
                table{
                    tbody{
                        @for line in file.patch.lines().skip(1){
                            (diff_row(line,&mut numbers))
                        }
                    }
                }
            }
        }
    }
}

fn diff_row(line: &str, numbers: &mut Option<(usize, usize)>) -> Markup {
    if line.starts_with("@@") {
        let mut range = line
            .split_whitespace()
            .skip(1)
            .map(|n| n.get(1..)?.split(',').next()?.parse().ok());
        *numbers = range.next().flatten().zip(range.next().flatten());
        return html! {tr.hunk{td colspan="3"{(line)}}};
    }
    if numbers.is_none() || line.starts_with('\\') {
        return html! {
            @if !line.starts_with("--- ") && !line.starts_with("+++ "){tr.hunk{td colspan="3"{(line)}}}
        };
    }
    let (old, new) = numbers.as_mut().unwrap();
    let insert = line.starts_with('+');
    let delete = line.starts_with('-');
    let row = html! {
        tr.insert[insert].delete[delete]{
            td.num{@if !insert{(*old)}}
            td.num{@if !delete{(*new)}}
            td.code{(line)}
        }
    };
    *old += usize::from(!insert);
    *new += usize::from(!delete);
    row
}
