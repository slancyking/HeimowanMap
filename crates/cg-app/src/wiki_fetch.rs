use cg_tasks::WikiPage;
use std::process::Command;

const MAX_WIKI_BYTES: usize = 2 * 1024 * 1024;

pub(crate) fn fetch_wiki_page(url: &str, fetched_at: i64) -> Result<WikiPage, String> {
    let parsed = url::Url::parse(url.trim()).map_err(|_| "请输入有效的 http 或 https 链接")?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("只支持 http 或 https 链接".to_owned());
    }
    let mut command = Command::new("curl.exe");
    command.args([
        "--location",
        "--silent",
        "--show-error",
        "--fail",
        "--max-time",
        "15",
        "--max-redirs",
        "5",
        "--proto",
        "=http,https",
        "--proto-redir",
        "=http,https",
        "--max-filesize",
        "2097152",
        "--header",
        "User-Agent: Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
        "--header",
        "Accept: text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        "--header",
        "Accept-Language: zh-TW,zh;q=0.9,en;q=0.8",
        url.trim(),
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let output = command
        .output()
        .map_err(|error| format!("无法启动读取程序：{error}"))?;
    if !output.status.success() {
        let detail = String::from_utf8_lossy(&output.stderr);
        return Err(format!("读取 Wiki 失败：{}", detail.trim()));
    }
    if output.stdout.len() > MAX_WIKI_BYTES {
        return Err("Wiki 页面超过 2 MiB，未导入".to_owned());
    }
    let html = String::from_utf8_lossy(&output.stdout).into_owned();
    if html.trim().is_empty() {
        return Err("Wiki 返回了空页面".to_owned());
    }
    Ok(WikiPage {
        url: url.trim().to_owned(),
        title: String::new(),
        html,
        fetched_at,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wiki_fetch_accepts_only_web_urls_before_starting_curl() {
        assert!(fetch_wiki_page("file:///C:/secret.html", 1).is_err());
        assert!(fetch_wiki_page("not a url", 1).is_err());
    }

    #[test]
    #[ignore = "requires live access to Gamerch"]
    fn gamerch_task_page_fetches_and_parses_end_to_end() {
        let page = fetch_wiki_page("https://gamerch.com/blue-cg/453619", 1).unwrap();
        let parsed = cg_tasks::WikiAdapterRegistry::bundled()
            .parse(&page)
            .unwrap();
        assert!(parsed.draft.steps.len() >= 2);
        assert!(!parsed.draft.title.is_empty());

        let branch_page = fetch_wiki_page("https://gamerch.com/blue-cg/453164", 1).unwrap();
        let branch_parsed = cg_tasks::WikiAdapterRegistry::bundled()
            .parse(&branch_page)
            .unwrap();
        let step_ten = branch_parsed
            .draft
            .steps
            .iter()
            .find(|step| step.branches.len() >= 3)
            .expect("page 453164 must retain its 10a/10b/10c branches");
        assert_eq!(
            step_ten
                .branches
                .iter()
                .map(|branch| branch.label.as_str())
                .collect::<Vec<_>>(),
            ["10a", "10b", "10c"]
        );

        let nested_page = fetch_wiki_page("https://gamerch.com/blue-cg/452315", 1).unwrap();
        let nested_parsed = cg_tasks::WikiAdapterRegistry::bundled()
            .parse(&nested_page)
            .unwrap();
        assert_eq!(nested_parsed.draft.steps.len(), 16);
        for number in 1..=16 {
            assert!(
                nested_parsed
                    .draft
                    .steps
                    .iter()
                    .any(|step| step.instruction.starts_with(&format!("{number}."))),
                "nested step {number} was dropped"
            );
        }
    }

    #[test]
    #[ignore = "manual live survey of Gamerch task layouts"]
    fn survey_gamerch_task_page_structures() {
        let urls = [
            "453348", "452198", "452181", "453474", "452873", "452875", "452872", "453377",
            "453067", "452929", "453427", "453194", "453184", "453243", "454184", "452601",
            "454194", "454521", "452313", "452732", "453328", "453619", "453164", "452315",
        ];
        let handles: Vec<_> = urls
            .iter()
            .map(|id| {
                let id = *id;
                std::thread::spawn(move || {
                    let page = fetch_wiki_page(&format!("https://gamerch.com/blue-cg/{id}"), 1);
                    (id, page)
                })
            })
            .collect();
        let registry = cg_tasks::WikiAdapterRegistry::bundled();
        for handle in handles {
            let (id, page) = handle.join().unwrap();
            match page {
                Err(error) => println!("{id}\tFETCH\t{error}"),
                Ok(page) => match registry.parse(&page) {
                    Err(error) => println!("{id}\tPARSE\t{error}"),
                    Ok(parsed) => {
                        let steps = parsed.draft.steps.len();
                        let branches = parsed
                            .draft
                            .steps
                            .iter()
                            .map(|step| step.branches.len())
                            .sum::<usize>();
                        let coords = parsed
                            .draft
                            .steps
                            .iter()
                            .flat_map(|step| {
                                step.candidates.iter().chain(
                                    step.branches
                                        .iter()
                                        .flat_map(|branch| branch.candidates.iter()),
                                )
                            })
                            .filter(|candidate| candidate.east.is_some())
                            .count();
                        println!(
                            "{id}\tOK\tsteps={steps}\tbranches={branches}\tcoords={coords}\tissues={}\t{}",
                            parsed.issues.len(),
                            parsed.draft.title
                        );
                    }
                },
            }
        }
    }
}
