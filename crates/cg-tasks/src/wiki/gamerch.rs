use super::{
    DraftTaskGuide, ImportIssue, ImportIssueKind, ParsedTask, TargetCandidate, TaskDraftBranch,
    TaskDraftStep, WikiAdapter, WikiPage, WikiParseError,
};
use crate::model::{TaskSource, TaskTargetKind};
use regex::Regex;
use scraper::{ElementRef, Html, Selector};

pub struct GamerchBlueCgV1;

impl WikiAdapter for GamerchBlueCgV1 {
    fn id(&self) -> &'static str {
        "gamerch-blue-cg:v1"
    }

    fn matches(&self, url: &str) -> bool {
        let Ok(url) = url.trim().parse::<url::Url>() else {
            return false;
        };
        url.host_str() == Some("gamerch.com")
            && url.path().strip_prefix("/blue-cg/").is_some_and(|tail| {
                !tail.is_empty() && tail.bytes().all(|byte| byte.is_ascii_digit())
            })
    }

    fn parse(&self, page: &WikiPage) -> Result<ParsedTask, WikiParseError> {
        let document = Html::parse_document(&page.html);
        let main_selector = Selector::parse("div.markup.mu").expect("static selector");
        let main = document
            .select(&main_selector)
            .next()
            .ok_or_else(|| WikiParseError::new("这个页面没有可识别的攻略正文，可能已经改版"))?;
        let title = document
            .select(&Selector::parse("h1").expect("static selector"))
            .next()
            .map(element_text)
            .filter(|title| !title.is_empty())
            .unwrap_or_else(|| page.title.clone());
        let has_flow_heading = main
            .select(&Selector::parse("h2").expect("static selector"))
            .any(|heading| element_text(heading) == "任務流程");
        if !has_flow_heading {
            return Err(WikiParseError::new("页面中没有“任務流程”段落"));
        }
        let flow_elements = collect_flow_elements(main);

        let coordinate_dot_pattern =
            Regex::new(r"(\d{1,3})\s*[.．]\s*(\d{1,3})").expect("static coordinate regex");
        // Comma coordinates are only trusted inside parentheses. Without this guard,
        // formatted money such as 10,000G would become the false coordinate (10, 0).
        let coordinate_comma_pattern = Regex::new(r"[（(]\s*(\d{1,3})\s*[,，]\s*(\d{1,3})\s*[)）]")
            .expect("static comma coordinate regex");
        let number_pattern = Regex::new(r"^\s*(\d+)\s*[.．、]\s*(.+)$").expect("static step regex");
        let branch_pattern = Regex::new(r"^\s*(\d+)\s*([A-Za-zＡ-Ｚａ-ｚ])\s*[.．、]\s*(.+)$")
            .expect("static branch regex");
        let link_selector = Selector::parse("a[href]").expect("static selector");
        let row_selector = Selector::parse("tr").expect("static selector");
        let cell_selector = Selector::parse("th,td").expect("static selector");
        let mut steps = Vec::<TaskDraftStep>::new();
        let mut issues = Vec::new();

        for element in flow_elements {
            let tag = element.value().name();
            if tag == "p" {
                let raw = element_text(element);
                let plain = collapse_whitespace(&raw);
                if plain.is_empty() {
                    continue;
                }
                let numbered = number_pattern.captures(&plain);
                let is_step = numbered.is_some();
                if is_step {
                    steps.push(TaskDraftStep {
                        title: numbered
                            .as_ref()
                            .and_then(|capture| capture.get(2))
                            .map(|title| shorten_title(title.as_str()))
                            .unwrap_or_else(|| format!("步骤 {}", steps.len() + 1)),
                        instruction: plain.clone(),
                        optional: plain.contains("可選")
                            || plain.contains("可选")
                            || plain.contains("自由選擇是否"),
                        candidates: Vec::new(),
                        branches: Vec::new(),
                    });
                }
                let step_number = steps.len();
                let Some(step) = steps.last_mut() else {
                    continue;
                };
                let maps = page_links(element, &link_selector);
                for (east, south, start) in
                    coordinates_in_text(&plain, &coordinate_dot_pattern, &coordinate_comma_pattern)
                {
                    let map_name = nearest_map(start, &maps).unwrap_or_default();
                    if map_name.is_empty() {
                        issues.push(ImportIssue {
                            kind: ImportIssueKind::UnknownMap,
                            step_index: Some(step_number - 1),
                            field: Some("map_name".into()),
                            message: format!("第 {step_number} 步的坐标 ({east},{south}) 前没有明确地图，请在保存前选择"),
                        });
                    }
                    step.candidates.push(TargetCandidate {
                        map_name,
                        label: format!("第 {step_number} 步坐标"),
                        kind: TaskTargetKind::Location,
                        east: Some(east),
                        south: Some(south),
                        source_text: plain.clone(),
                    });
                }
            } else if tag == "div" && element.value().classes().any(|class| class == "mu__table") {
                for row in element.select(&row_selector) {
                    let cells: Vec<_> = row.select(&cell_selector).collect();
                    let row_text = collapse_whitespace(&element_text(row));
                    if let Some(branch) = branch_pattern.captures(&row_text) {
                        let Some(step_number) = branch
                            .get(1)
                            .and_then(|value| value.as_str().parse::<usize>().ok())
                        else {
                            continue;
                        };
                        let suffix = branch
                            .get(2)
                            .map(|value| value.as_str().to_owned())
                            .unwrap_or_default();
                        let branch_label = format!("{step_number}{suffix}");
                        let branch_text = branch
                            .get(3)
                            .map(|value| value.as_str().to_owned())
                            .unwrap_or_default();
                        let parent_index = if step_number == steps.len() + 1 {
                            steps.push(TaskDraftStep {
                                title: format!("第 {step_number} 步（按情况选择分支）"),
                                instruction: "根据当前情况选择以下任一路径；完成任意一条即可继续。"
                                    .to_owned(),
                                optional: false,
                                candidates: Vec::new(),
                                branches: Vec::new(),
                            });
                            steps.len() - 1
                        } else if step_number > 0 && step_number <= steps.len() {
                            step_number - 1
                        } else {
                            issues.push(ImportIssue {
                                kind: ImportIssueKind::MissingCoordinate,
                                step_index: None,
                                field: Some("branches".into()),
                                message: format!(
                                    "识别到分支 {branch_label}，但找不到所属的步骤 {step_number}"
                                ),
                            });
                            continue;
                        };
                        let maps = page_links(row, &link_selector);
                        let mut candidates = Vec::new();
                        for (east, south, start) in coordinates_in_text(
                            &row_text,
                            &coordinate_dot_pattern,
                            &coordinate_comma_pattern,
                        ) {
                            let map_name = nearest_map(start, &maps).unwrap_or_default();
                            if map_name.is_empty() {
                                issues.push(ImportIssue {
                                    kind: ImportIssueKind::UnknownMap,
                                    step_index: Some(parent_index),
                                    field: Some("branches.map_name".into()),
                                    message: format!(
                                        "分支 {branch_label} 的坐标 ({east},{south}) 前没有明确地图，请在保存前选择"
                                    ),
                                });
                            }
                            candidates.push(TargetCandidate {
                                map_name,
                                label: format!("分支 {branch_label} 坐标"),
                                kind: TaskTargetKind::Location,
                                east: Some(east),
                                south: Some(south),
                                source_text: row_text.clone(),
                            });
                        }
                        steps[parent_index].branches.push(TaskDraftBranch {
                            label: branch_label,
                            instruction: if branch_text.is_empty() {
                                row_text
                            } else {
                                branch_text
                            },
                            candidates,
                        });
                        continue;
                    }
                    if cells.len() < 2 {
                        continue;
                    }
                    let step_number = steps.len();
                    let Some(step) = steps.last_mut() else {
                        continue;
                    };
                    let fallback_map = step
                        .candidates
                        .iter()
                        .rev()
                        .find(|candidate| !candidate.map_name.is_empty())
                        .map(|candidate| candidate.map_name.clone())
                        .unwrap_or_default();
                    let first = element_text(cells[0]);
                    let second = element_text(cells[1]);
                    let map_name = page_links(cells[1], &link_selector)
                        .first()
                        .map(|(_, name)| name.clone())
                        .unwrap_or_else(|| fallback_map.clone());
                    for (east, south, _) in coordinates_in_text(
                        &second,
                        &coordinate_dot_pattern,
                        &coordinate_comma_pattern,
                    ) {
                        if map_name.is_empty() {
                            issues.push(ImportIssue {
                                kind: ImportIssueKind::UnknownMap,
                                step_index: Some(step_number - 1),
                                field: Some("map_name".into()),
                                message: format!(
                                    "第 {step_number} 步表格坐标 ({east},{south}) 缺少地图，请在保存前选择",
                                ),
                            });
                        }
                        step.candidates.push(TargetCandidate {
                            map_name: map_name.clone(),
                            label: if first.is_empty() {
                                format!("表格目标 ({east},{south})")
                            } else {
                                first.clone()
                            },
                            kind: TaskTargetKind::Location,
                            east: Some(east),
                            south: Some(south),
                            source_text: second.clone(),
                        });
                    }
                }
            }
        }
        if steps.is_empty() {
            return Err(WikiParseError::new(
                "“任務流程”中没有识别到编号步骤，请使用正文草稿或手动新建",
            ));
        }
        Ok(ParsedTask {
            draft: DraftTaskGuide {
                title,
                summary: String::new(),
                source: TaskSource {
                    url: Some(page.url.clone()),
                    title: "水藍魔力攻略 Wiki".to_owned(),
                    captured_at: Some(page.fetched_at),
                    adapter: Some(self.id().to_owned()),
                },
                steps,
                issues: issues.clone(),
            },
            issues,
        })
    }
}

fn collect_flow_elements<'a>(main: ElementRef<'a>) -> Vec<ElementRef<'a>> {
    fn visit<'a>(
        element: ElementRef<'a>,
        inside_flow: &mut bool,
        stopped: &mut bool,
        output: &mut Vec<ElementRef<'a>>,
    ) {
        if *stopped {
            return;
        }
        let tag = element.value().name();
        if tag == "h2" && element_text(element) == "任務流程" {
            *inside_flow = true;
            return;
        }
        if *inside_flow && matches!(tag, "h1" | "h2" | "h3") {
            *stopped = true;
            return;
        }
        if *inside_flow {
            let is_content_table =
                tag == "div" && element.value().classes().any(|class| class == "mu__table");
            if tag == "p" || is_content_table {
                output.push(element);
                return;
            }
        }
        for child in element.children().filter_map(ElementRef::wrap) {
            visit(child, inside_flow, stopped, output);
        }
    }

    let mut inside_flow = false;
    let mut stopped = false;
    let mut output = Vec::new();
    for child in main.children().filter_map(ElementRef::wrap) {
        visit(child, &mut inside_flow, &mut stopped, &mut output);
    }
    output
}

fn element_text(element: ElementRef<'_>) -> String {
    element
        .text()
        .collect::<Vec<_>>()
        .join(" ")
        .trim()
        .to_owned()
}

fn collapse_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn coordinates_in_text(
    text: &str,
    dot_pattern: &Regex,
    comma_pattern: &Regex,
) -> Vec<(i32, i32, usize)> {
    let mut coordinates = Vec::new();
    for pattern in [dot_pattern, comma_pattern] {
        coordinates.extend(pattern.captures_iter(text).filter_map(|capture| {
            let east = capture[1].parse::<i32>().ok()?;
            let south = capture[2].parse::<i32>().ok()?;
            Some((east, south, capture.get(0)?.start()))
        }));
    }
    coordinates.sort_by_key(|(_, _, start)| *start);
    coordinates.dedup_by_key(|(_, _, start)| *start);
    coordinates
}

fn page_links(element: ElementRef<'_>, selector: &Selector) -> Vec<(usize, String)> {
    let text = collapse_whitespace(&element_text(element));
    let mut cursor = 0;
    let mut links = Vec::new();
    for link in element.select(selector) {
        let href = link.value().attr("href").unwrap_or_default();
        if !(href.starts_with("https://gamerch.com/blue-cg/") || href.starts_with("/blue-cg/"))
            || href.contains("jump?")
        {
            continue;
        }
        let name = collapse_whitespace(&element_text(link));
        if name.is_empty() {
            continue;
        }
        let position = text[cursor..]
            .find(&name)
            .map(|offset| cursor + offset)
            .or_else(|| text.find(&name));
        if let Some(position) = position {
            cursor = position + name.len();
            links.push((position, name));
        }
    }
    links
}

fn nearest_map(coordinate: usize, links: &[(usize, String)]) -> Option<String> {
    links
        .iter()
        .filter(|(position, _)| {
            *position <= coordinate && coordinate.saturating_sub(*position + 1) <= 80
        })
        .max_by_key(|(position, _)| *position)
        .map(|(_, name)| name.clone())
}

fn shorten_title(text: &str) -> String {
    let title: String = text.chars().take(42).collect();
    if title.chars().count() < text.chars().count() {
        format!("{title}…")
    } else {
        title
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_numbered_steps_coordinates_and_map_links() {
        let html = r#"<html><h1>測試任務</h1><div class="markup mu">
          <h2>任務流程</h2>
          <p>1.<a href="/blue-cg/453573">法蘭城</a> 職業介紹所(194.50)找桑佐(7.5)對話。</p>
          <p>2.到<a href="/blue-cg/452910">洞穴之村</a>2F 找勘助(120.166)，再前往丘斯特村。</p>
          <h3>參考資料</h3><p>不應解析</p>
        </div></html>"#;
        let parsed = GamerchBlueCgV1
            .parse(&WikiPage {
                url: "https://gamerch.com/blue-cg/453619".into(),
                title: String::new(),
                html: html.into(),
                fetched_at: 10,
            })
            .unwrap();
        assert_eq!(parsed.draft.title, "測試任務");
        assert_eq!(parsed.draft.steps.len(), 2);
        assert_eq!(parsed.draft.steps[0].candidates.len(), 2);
        assert_eq!(parsed.draft.steps[0].candidates[1].map_name, "法蘭城");
        assert_eq!(
            (
                parsed.draft.steps[1].candidates[0].east,
                parsed.draft.steps[1].candidates[0].south
            ),
            (Some(120), Some(166))
        );
        assert_eq!(
            parsed.draft.source.adapter.as_deref(),
            Some("gamerch-blue-cg:v1")
        );
    }

    #[test]
    fn table_coordinates_attach_to_the_preceding_flow_step() {
        let html = r#"<html><h1>材料任务</h1><div class="markup mu">
          <h2>任務流程</h2>
          <p>1.與<a href="/blue-cg/100">法蘭城</a>的隊長對話。</p>
          <p>2.收集以下材料。</p>
          <div class="mu__table"><table><tr>
            <th>清澈的泉水</th><td><a href="/blue-cg/200">布拉基姆高地</a>(174.116)</td>
          </tr></table></div>
          <h2>任務資料</h2><p>不解析</p>
        </div></html>"#;
        let parsed = GamerchBlueCgV1
            .parse(&WikiPage {
                url: "https://gamerch.com/blue-cg/453619".into(),
                title: String::new(),
                html: html.into(),
                fetched_at: 10,
            })
            .unwrap();
        assert_eq!(parsed.draft.steps.len(), 2);
        let target = &parsed.draft.steps[1].candidates[0];
        assert_eq!(target.label, "清澈的泉水");
        assert_eq!(target.map_name, "布拉基姆高地");
        assert_eq!((target.east, target.south), (Some(174), Some(116)));
    }

    #[test]
    fn lettered_table_rows_become_branches_instead_of_missing_steps() {
        let html = r#"<html><h1>分支任务</h1><div class="markup mu">
          <h2>任務流程</h2>
          <p>1.第一步。</p><p>2.第二步。</p><p>3.第三步。</p>
          <p>4.第四步。</p><p>5.第五步。</p><p>6.第六步。</p>
          <p>7.第七步。</p><p>8.第八步。</p>
          <p>9.通過隨機迷宮，抵達最底層。</p>
          <div class="mu__table"><table><tbody>
            <tr><td>10a. 第一晚抵達：在染血的劍(15,8)周圍使用筆記。</td></tr>
            <tr><td>10b. 第二晚抵達：在屍體(13,8)周圍使用並傳出。</td></tr>
            <tr><td>10c. 第三晚抵達：發現怨靈，跳至步驟13。</td></tr>
          </tbody></table></div>
          <p>11.返回波比(44,24)對話。</p>
        </div></html>"#;
        let parsed = GamerchBlueCgV1
            .parse(&WikiPage {
                url: "https://gamerch.com/blue-cg/453164".into(),
                title: String::new(),
                html: html.into(),
                fetched_at: 10,
            })
            .unwrap();
        assert_eq!(parsed.draft.steps.len(), 11);
        let branching = &parsed.draft.steps[9];
        assert!(branching.title.contains("第 10 步"));
        assert_eq!(
            branching
                .branches
                .iter()
                .map(|branch| branch.label.as_str())
                .collect::<Vec<_>>(),
            ["10a", "10b", "10c"]
        );
        assert_eq!(branching.branches[0].candidates[0].east, Some(15));
        assert_eq!(branching.branches[0].candidates[0].south, Some(8));
        assert!(parsed.draft.steps[10].title.contains("返回波比"));
    }

    #[test]
    fn comma_coordinates_require_parentheses_and_money_is_not_a_coordinate() {
        let html = r#"<html><h1>金錢測試</h1><div class="markup mu">
          <h2>任務流程</h2>
          <p>1.花費 10,000G 後前往<a href="/blue-cg/100">法蘭城</a>(15,8)。</p>
        </div></html>"#;
        let parsed = GamerchBlueCgV1
            .parse(&WikiPage {
                url: "https://gamerch.com/blue-cg/453164".into(),
                title: String::new(),
                html: html.into(),
                fetched_at: 1,
            })
            .unwrap();
        let candidates = &parsed.draft.steps[0].candidates;
        assert_eq!(candidates.len(), 1);
        assert_eq!(
            (candidates[0].east, candidates[0].south),
            (Some(15), Some(8))
        );
    }

    #[test]
    fn numbered_steps_inside_nested_strategy_boxes_are_not_dropped() {
        let html = r#"<html><h1>嵌套流程任務</h1><div class="markup mu">
          <h2>任務流程</h2>
          <p>1.第一步。</p><p>2.第二步。</p><p>3.第三步。</p><p>4.進入迷宮。</p>
          <div class="mu__box"><div class="mu__box">
            <p>5.在第十層與守衛(22,14)戰鬥。</p>
            <div class="mu__table"><table><tbody>
              <tr><td>BOSS名稱</td><td>等級</td><td>數量</td></tr>
              <tr><td>守衛</td><td>65</td><td>1</td></tr>
            </tbody></table></div>
          </div></div>
          <p>6.戰鬥後取得道具。</p>
          <div class="mu__box"><p>7.在第二十層繼續戰鬥。</p></div>
          <h3>參考資料</h3><p>99.這不是任務步驟。</p>
        </div></html>"#;
        let parsed = GamerchBlueCgV1
            .parse(&WikiPage {
                url: "https://gamerch.com/blue-cg/452315".into(),
                title: String::new(),
                html: html.into(),
                fetched_at: 1,
            })
            .unwrap();
        assert_eq!(
            parsed
                .draft
                .steps
                .iter()
                .map(|step| step.title.as_str())
                .collect::<Vec<_>>(),
            [
                "第一步。",
                "第二步。",
                "第三步。",
                "進入迷宮。",
                "在第十層與守衛(22,14)戰鬥。",
                "戰鬥後取得道具。",
                "在第二十層繼續戰鬥。"
            ]
        );
        assert_eq!(parsed.draft.steps[4].candidates[0].east, Some(22));
    }
}
