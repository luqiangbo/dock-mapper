//! 截图文字翻译：保留块身份、本地术语优先，完整返回后才允许发布。
use super::{
    BlockTranslationRequest, TranslationBlock, blocks,
    settings::{Language, TranslationConfig},
};
use std::collections::{HashMap, HashSet};

pub fn clean_text(text: &str) -> String {
    text.chars()
        .map(|c| {
            if matches!(c as u32, 0x1f000..=0x1faff | 0xfe0e..=0xfe0f | 0x200d)
                || "☆★●○◉◎◦•▪▫■□◆◇▲△▼▽▶▷◀◁▸▹▾▿✓✔✕✖✗✘☑☐☒⚙⚠ℹ↗↘↙↖→←↑↓⇒⇐⌘⌥⌃⇧⏎⌫⎋⋮⋯☰".contains(c)
            {
                ' '
            } else {
                c
            }
        })
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn should_skip(text: &str) -> bool {
    let text = clean_text(text);
    if !text.chars().any(char::is_alphabetic) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    if lower
        .strip_prefix('v')
        .is_some_and(|s| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit() || c == '.'))
    {
        return true;
    }
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("www.")
        || (text.starts_with('@') && !text.contains(char::is_whitespace))
        || text
            .strip_prefix('#')
            .is_some_and(|id| !id.is_empty() && id.chars().all(|c| c.is_ascii_digit()))
    {
        return true;
    }
    if !text.contains(char::is_whitespace)
        && ((text.is_ascii() && (text.contains('/') || text.contains('\\')))
            || (text.contains('+')
                && ["ctrl+", "alt+", "shift+", "win+", "cmd+"]
                    .iter()
                    .any(|s| lower.starts_with(s)))
            || (text.chars().any(|c| c.is_ascii_digit())
                && (text.contains('_') || text.contains('-'))))
    {
        return true;
    }
    let words: Vec<_> = text.split_whitespace().collect();
    words.len() <= 4
        && words.iter().all(|w| {
            matches!(
                *w,
                "Go" | "Rust"
                    | "Python"
                    | "TypeScript"
                    | "JavaScript"
                    | "Java"
                    | "C"
                    | "C++"
                    | "C#"
                    | "HTML"
                    | "CSS"
                    | "JSON"
                    | "SQL"
                    | "Shell"
                    | "PowerShell"
                    | "Markdown"
                    | "TOML"
                    | "YAML"
            ) || !w.chars().any(char::is_alphabetic)
                || (w.chars().next().is_some_and(|c| c.is_ascii_digit())
                    && w.chars()
                        .all(|c| c.is_ascii_digit() || ".,%kKmMbB".contains(c)))
        })
}

fn normalized(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn lookup(text: &str, target: Language, custom: &[(String, String)]) -> Option<String> {
    if text.chars().count() > 48 {
        return None;
    }
    let (core, suffix) = if text.ends_with("...") || text.ends_with('…') {
        (text.trim_end_matches(['.', '…']).trim_end(), "…")
    } else if text.ends_with([':', '：']) {
        (text.trim_end_matches([':', '：']).trim_end(), "：")
    } else {
        (text, "")
    };
    let key = normalized(core);
    if let Some((_, value)) = custom.iter().rev().find(|(k, _)| normalized(k) == key) {
        return Some(format!("{value}{suffix}"));
    }
    if target != Language::Zh {
        return None;
    }
    UI_GLOSSARY
        .iter()
        .find(|(k, _)| *k == key)
        .map(|(_, v)| format!("{v}{suffix}"))
}

fn plan(
    input: Vec<TranslationBlock>,
    target: Language,
    custom: &str,
) -> Result<
    (
        Vec<TranslationBlock>,
        Vec<TranslationBlock>,
        Vec<TranslationBlock>,
    ),
    String,
> {
    let glossary = super::settings::parse_glossary_entries(custom);
    let mut ids = HashSet::new();
    let mut all = Vec::new();
    let mut local = Vec::new();
    let mut remote = Vec::new();
    for mut block in input {
        if !ids.insert(block.id) {
            return Err("翻译文字块标识重复".into());
        }
        block.text = clean_text(&block.text);
        if should_skip(&block.text) {
            continue;
        }
        all.push(block.clone());
        if let Some(text) = lookup(&block.text, target, &glossary) {
            local.push(TranslationBlock { text, ..block });
        } else {
            remote.push(block);
        }
    }
    if all.iter().map(|b| b.text.chars().count()).sum::<usize>() > 5000 {
        return Err("文字超过 5,000 字符，请缩小选区".into());
    }
    Ok((all, local, remote))
}

fn assemble(
    expected: &[TranslationBlock],
    results: Vec<TranslationBlock>,
) -> Result<Vec<TranslationBlock>, String> {
    let mut mapped = HashMap::new();
    for mut block in results {
        let cleaned = clean_text(&block.text);
        block.text = if cleaned.is_empty() {
            block.text.trim().to_owned()
        } else {
            cleaned
        };
        if block.text.is_empty() || mapped.insert(block.id, block).is_some() {
            return Err("译文文字块不完整或标识重复，请重试".into());
        }
    }
    if mapped.len() != expected.len() {
        return Err("译文文字块不完整，请重试".into());
    }
    expected
        .iter()
        .map(|b| {
            mapped
                .remove(&b.id)
                .ok_or_else(|| "译文文字块不完整，请重试".into())
        })
        .collect()
}

/// 配置取同一快照；全本地命中不要求远端凭据，截图固定自动源语言。
pub async fn translate(
    config: &TranslationConfig,
    input: Vec<TranslationBlock>,
    target: Language,
) -> Result<Vec<TranslationBlock>, String> {
    if target == Language::Auto {
        return Err("请选择目标语言".into());
    }
    let (expected, mut local, remote) = plan(input, target, &config.custom_glossary)?;
    if !remote.is_empty() {
        if !super::settings::is_ready(config, config.provider) {
            return Err("当前翻译引擎尚未配置完整凭据，请先在「翻译设置」填写并测试".into());
        }
        let mut unique_remote = Vec::with_capacity(remote.len());
        let mut text_to_first_id: HashMap<String, u32> = HashMap::with_capacity(remote.len());
        let mut duplicates: HashMap<u32, Vec<u32>> = HashMap::new();
        for block in remote {
            if let Some(&first_id) = text_to_first_id.get(&block.text) {
                duplicates.entry(first_id).or_default().push(block.id);
            } else {
                text_to_first_id.insert(block.text.clone(), block.id);
                unique_remote.push(block);
            }
        }
        let translated = blocks::translate_many(
            config,
            BlockTranslationRequest {
                blocks: unique_remote,
                provider: config.provider,
                source: Language::Auto,
                target,
            },
        )
        .await?;
        for block in translated {
            if let Some(dup_ids) = duplicates.remove(&block.id) {
                for dup_id in dup_ids {
                    local.push(TranslationBlock {
                        id: dup_id,
                        text: block.text.clone(),
                        fixed_source: block.fixed_source.clone(),
                    });
                }
            }
            local.push(block);
        }
    }
    assemble(&expected, local)
}

// 沿用 064065d 的软件 UI 词表，避免菜单孤词被字面直译。
const UI_GLOSSARY: &[(&str, &str)] = &[
    ("file", "文件"),
    ("edit", "编辑"),
    ("view", "视图"),
    ("selection", "选择"),
    ("go", "转到"),
    ("run", "运行"),
    ("terminal", "终端"),
    ("window", "窗口"),
    ("help", "帮助"),
    ("tools", "工具"),
    ("insert", "插入"),
    ("format", "格式"),
    ("navigate", "导航"),
    ("code", "代码"),
    ("refactor", "重构"),
    ("build", "构建"),
    ("debug", "调试"),
    ("analyze", "分析"),
    ("vcs", "版本控制"),
    ("new", "新建"),
    ("new file", "新建文件"),
    ("new folder", "新建文件夹"),
    ("new window", "新建窗口"),
    ("new tab", "新建标签页"),
    ("open", "打开"),
    ("open file", "打开文件"),
    ("open folder", "打开文件夹"),
    ("open recent", "打开最近"),
    ("open workspace", "打开工作区"),
    ("save", "保存"),
    ("save as", "另存为"),
    ("save all", "全部保存"),
    ("auto save", "自动保存"),
    ("revert", "还原"),
    ("close", "关闭"),
    ("close tab", "关闭标签页"),
    ("close editor", "关闭编辑器"),
    ("close folder", "关闭文件夹"),
    ("close window", "关闭窗口"),
    ("close all", "全部关闭"),
    ("close others", "关闭其他"),
    ("exit", "退出"),
    ("quit", "退出"),
    ("import", "导入"),
    ("export", "导出"),
    ("print", "打印"),
    ("preview", "预览"),
    ("share", "分享"),
    ("download", "下载"),
    ("downloads", "下载"),
    ("upload", "上传"),
    ("undo", "撤销"),
    ("redo", "重做"),
    ("cut", "剪切"),
    ("copy", "复制"),
    ("copy path", "复制路径"),
    ("copy relative path", "复制相对路径"),
    ("copy link", "复制链接"),
    ("paste", "粘贴"),
    ("delete", "删除"),
    ("remove", "移除"),
    ("clear", "清除"),
    ("clear all", "全部清除"),
    ("rename", "重命名"),
    ("duplicate", "创建副本"),
    ("select all", "全选"),
    ("find", "查找"),
    ("replace", "替换"),
    ("find in files", "在文件中查找"),
    ("replace in files", "在文件中替换"),
    ("search", "搜索"),
    ("filter", "筛选"),
    ("sort", "排序"),
    ("ok", "确定"),
    ("confirm", "确认"),
    ("cancel", "取消"),
    ("apply", "应用"),
    ("done", "完成"),
    ("finish", "完成"),
    ("continue", "继续"),
    ("next", "下一步"),
    ("previous", "上一步"),
    ("back", "后退"),
    ("forward", "前进"),
    ("retry", "重试"),
    ("reset", "重置"),
    ("restore", "恢复"),
    ("refresh", "刷新"),
    ("reload", "重新加载"),
    ("reload window", "重新加载窗口"),
    ("create", "创建"),
    ("add", "添加"),
    ("enable", "启用"),
    ("disable", "禁用"),
    ("install", "安装"),
    ("uninstall", "卸载"),
    ("update", "更新"),
    ("upgrade", "升级"),
    ("check for updates", "检查更新"),
    ("submit", "提交"),
    ("skip", "跳过"),
    ("dismiss", "忽略"),
    ("learn", "了解"),
    ("learn more", "了解更多"),
    ("appearance", "外观"),
    ("layout", "布局"),
    ("theme", "主题"),
    ("color theme", "颜色主题"),
    ("light", "浅色"),
    ("dark", "深色"),
    ("auto", "自动"),
    ("system", "系统"),
    ("zoom in", "放大"),
    ("zoom out", "缩小"),
    ("reset zoom", "重置缩放"),
    ("full screen", "全屏"),
    ("fullscreen", "全屏"),
    ("toggle", "切换"),
    ("show", "显示"),
    ("hide", "隐藏"),
    ("sidebar", "侧边栏"),
    ("side bar", "侧边栏"),
    ("status bar", "状态栏"),
    ("menu bar", "菜单栏"),
    ("toolbar", "工具栏"),
    ("activity bar", "活动栏"),
    ("command palette", "命令面板"),
    ("split right", "向右拆分"),
    ("split down", "向下拆分"),
    ("split up", "向上拆分"),
    ("split left", "向左拆分"),
    ("pin", "固定"),
    ("unpin", "取消固定"),
    ("collapse all", "全部折叠"),
    ("expand all", "全部展开"),
    ("word wrap", "自动换行"),
    ("minimap", "缩略图"),
    ("breadcrumbs", "导航路径"),
    ("explorer", "资源管理器"),
    ("workspace", "工作区"),
    ("outline", "大纲"),
    ("timeline", "时间线"),
    ("problems", "问题"),
    ("output", "输出"),
    ("ports", "端口"),
    ("overview", "概览"),
    ("dashboard", "仪表盘"),
    ("settings", "设置"),
    ("preferences", "首选项"),
    ("options", "选项"),
    ("configuration", "配置"),
    ("config", "配置"),
    ("general", "常规"),
    ("advanced", "高级"),
    ("language", "语言"),
    ("privacy", "隐私"),
    ("security", "安全"),
    ("notifications", "通知"),
    ("account", "账号"),
    ("accounts", "账号"),
    ("profile", "个人资料"),
    ("sign in", "登录"),
    ("sign out", "退出登录"),
    ("log in", "登录"),
    ("log out", "退出登录"),
    ("login", "登录"),
    ("logout", "退出登录"),
    ("keyboard shortcuts", "键盘快捷方式"),
    ("shortcuts", "快捷键"),
    ("keybindings", "按键绑定"),
    ("extensions", "扩展"),
    ("plugins", "插件"),
    ("default", "默认"),
    ("defaults", "默认值"),
    ("properties", "属性"),
    ("details", "详细信息"),
    ("info", "信息"),
    ("status", "状态"),
    ("logs", "日志"),
    ("history", "历史记录"),
    ("bookmarks", "书签"),
    ("about", "关于"),
    ("docs", "文档"),
    ("documentation", "文档"),
    ("release notes", "发行说明"),
    ("commit", "提交"),
    ("branch", "分支"),
    ("branches", "分支"),
    ("merge", "合并"),
    ("rebase", "变基"),
    ("push", "推送"),
    ("pull", "拉取"),
    ("fetch", "获取"),
    ("stash", "贮藏"),
    ("diff", "差异"),
    ("clone", "克隆"),
    ("checkout", "检出"),
    ("pull request", "拉取请求"),
    ("pull requests", "拉取请求"),
    ("issues", "议题"),
    ("commits", "提交记录"),
    ("changes", "更改"),
    ("staged changes", "暂存的更改"),
    ("source control", "源代码管理"),
    ("inspect", "检查"),
    ("inspect element", "检查元素"),
    ("elements", "元素"),
    ("console", "控制台"),
    ("sources", "源代码"),
    ("network", "网络"),
    ("performance", "性能"),
    ("memory", "内存"),
    ("application", "应用"),
    ("storage", "存储"),
    ("compile", "编译"),
    ("test", "测试"),
    ("tests", "测试"),
    ("testing", "测试"),
    ("deploy", "部署"),
    ("start", "启动"),
    ("stop", "停止"),
    ("restart", "重启"),
    ("pause", "暂停"),
    ("resume", "继续"),
    ("step over", "单步跳过"),
    ("step into", "单步进入"),
    ("step out", "单步跳出"),
    ("breakpoints", "断点"),
    ("watch", "监视"),
    ("call stack", "调用堆栈"),
    ("variables", "变量"),
    ("format document", "格式化文档"),
    ("go to definition", "转到定义"),
    ("find all references", "查找所有引用"),
    ("quick fix", "快速修复"),
    ("reveal in file explorer", "在文件资源管理器中显示"),
    ("open in integrated terminal", "在集成终端中打开"),
];

#[cfg(test)]
mod tests {
    use super::*;
    fn block(id: u32, text: &str) -> TranslationBlock {
        TranslationBlock {
            id,
            text: text.into(),
            fixed_source: None,
        }
    }
    #[test]
    fn local_terms_preserve_ids_and_custom_overrides_without_network() {
        let (all, local, remote) = plan(
            vec![
                block(8, "View..."),
                block(3, "owner/repo"),
                block(9, "A technical explanation"),
            ],
            Language::Zh,
            "view=查看",
        )
        .unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(local[0].id, 8);
        assert_eq!(local[0].text, "查看…");
        assert_eq!(remote[0].id, 9);
        let result = assemble(&all, vec![block(9, "技术说明"), local[0].clone()]).unwrap();
        assert_eq!(result[0].id, 8);
    }
    #[test]
    fn rejects_missing_duplicate_and_wrong_ids() {
        let expected = vec![block(1, "a"), block(2, "b")];
        assert!(assemble(&expected, vec![block(1, "译文")]).is_err());
        assert!(assemble(&expected, vec![block(1, "译文"), block(1, "重复")]).is_err());
        assert!(assemble(&expected, vec![block(1, "译文"), block(3, "错位")]).is_err());
    }
    #[test]
    fn filters_metadata_but_preserves_natural_language() {
        for text in [
            "🚀 ☆",
            "Ctrl+N",
            "Go 26.5k",
            "owner/repo",
            "https://example.com",
            "v1.2.3",
        ] {
            assert!(should_skip(text), "{text}");
        }
        assert!(!should_skip("Open a new document"));
        assert!(!should_skip("# Getting started"));
        assert!(!should_skip("读取/写入"));
        assert!(plan(vec![block(1, &"文".repeat(5001))], Language::Zh, "").is_err());
    }

    #[tokio::test]
    async fn glossary_only_needs_no_remote_credentials() {
        let mut config = TranslationConfig::default();
        config.provider = crate::translation::settings::Provider::Baidu;
        let result = translate(
            &config,
            vec![block(4, "Run"), block(9, "View")],
            Language::Zh,
        )
        .await
        .unwrap();
        assert_eq!(result[0].text, "运行");
        assert_eq!(result[1].id, 9);
        assert!(
            translate(
                &config,
                vec![block(1, "A long sentence requiring a service")],
                Language::Zh
            )
            .await
            .is_err()
        );
    }
}
