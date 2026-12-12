//! 针对 PP-OCR 轻量混合模型吞掉英文词间空格的后处理恢复模块。
//!
//! 仅对明显粘连的纯英文片段执行基于词频的动态规划分词，并跳过 URL、文件路径、
//! 邮箱、下划线标识符与常见品牌/驼峰代码词，避免破坏正常英文与技术标识。

use std::{collections::HashMap, sync::OnceLock};

const HIGH_FREQ_WORDS: &str = "\
a an the and or but if of in on at to for with by from up down out into onto over under \
as is are was were be been being have has had do does did will would shall should can could \
may might must not no nor so yet than then that this these those there here where when what \
which who whom whose why how all any each every some many much more most few little other \
another such own same only just also very too even still back well now new old good bad \
great high low big small long short clear full empty free open close next last first second \
third one two three four five six seven eight nine ten zero i me my mine we us our ours you \
your yours he him his she her hers it its they them their theirs read write edit view run \
add added adding use used using make made making get got getting set sets setting put take \
took taken give gave given go goes went gone come came see saw seen know knew known think \
find found keep kept let begin began show shown try tried ask need feel become leave call \
work works working play move live hold bring happen provide sit stand lose pay meet include \
continue learn change lead understand watch follow follows following stop create speak allow \
spend grow win offer remember love consider appear buy wait serve send expect build stay \
fall cut reach kill remain suggest raise pass sell require report decide pull push fetch \
check checks checked checking copy paste save saved saving load loaded loading click select \
selected press enter type search filter sort link links tool tools title titles file files \
folder folders code text line lines list item items page pages menu window screen image name \
data info help note notes time date year day way part place case point number group problem \
fact word words";

const COMMON_AND_TECH_WORDS: &str = "\
about above access account accounts action actions active activity actual actually address \
admin advance advanced after again against agent agents agree agreement ahead alert align \
all allow allowed already always among amount analyze animation answer api app appear \
appearance application applications apply applied archive area around arrange array article \
aside asset assets assign assistant assume attach attempt attention attribute audio auth \
authenticate authentication author auto automatic automatically available average avoid aware \
away awesome background backup badge balance bar base based basic batch battery bear beat \
because become before behavior behind below bench benchmark beneath beside best better \
between beyond bill binary bind binding bit black blank block blocks blog blue board body \
bold book bookmark bookmarks boolean border both bottom bound box branch branches brand \
break breakpoint breakpoints brief bright broad broken browse browser bucket buffer bug bugs \
builder built bulk bullet bundle button buttons byte bytes cache cached call callback camera \
cancel cannot cap capability capacity capital capitalize capitalized caption capture card \
cards care careful carefully carry catalog category cause center central certain chain chair \
challenge chance channel chapter character characters charge chart chat cheap checklist \
choice choose chrome chunk circle cite claim class clean cleanup cli client clip clipboard \
clock clone closed closer cloud cluster cmd coding collapse collect collection color colors \
column columns combine command commands comment comments commit commits common community \
compact company compare compatibility compatible compile compiler complete completed complex \
component components compose compress compute computer concept condition config configuration \
configure configured confirm conflict connect connected connection console constant contact \
contain container contains content contents context continue contrast contribute contribution \
contributions control controls convert cookie cool coordinate coordinates core corner correct \
cost count counter country couple course cover coverage cpu crash create created creation \
credential credentials credit criteria critical crop cross css current currently cursor \
custom customize cut dark dashboard database debug debugger decay decide decision declare \
decode default defaults define defined definition delay delete deleted deliver delivery \
delta demo density deny depend dependency dependencies deploy deployment depth describe \
described description design desktop detail details detect detected detection dev develop \
developer developers development device devices devtools dialog dictionary diff difference \
different digital dimension direct direction directory disable disabled discard disconnect \
discover disk dispatch display distance distinct distribute distribution divide divider doc \
docs docker document documentation documents domain done double download downloads draft drag \
draw drawer drive driver drop dropdown dry due duplicate duration during dynamic earlier \
early ease easily east easy edge edges editor effect effective effects efficiency efficient \
effort either element elements else email embed embedded emit emoji empty enable enabled \
encode encoding end endpoint engine enhance enough ensure enterprise entire entry entries \
env environment equal equivalent err error errors escape especially essential establish \
estimate etc evaluate event events eventually ever everyone everything exact exactly example \
examples exceed except exception exchange exclude execute execution exist existing exit \
expand expect expected experience experiment explain explicit explore explorer export expose \
express expression extend extension extensions external extra extract eye face facility \
factor fail failed failure fair fall fallback false family famous fancy faq far fast faster \
favorite favorites feature features feed feedback feel fetch field fields figure filename \
fill filter final finally finance fine finish finished fire firefox firmware fix fixed flag \
flags flash flat flex flip float flow flush focus folder font fonts footer force foreground \
forget form format formatted formatting former formula forward found foundation frame \
framework free freeze frequency fresh friend front frontend full fullscreen function \
functions fund further future gain gallery game gap garbage gate gather gauge general \
generally generate generated generation generic genre gentle get git github global glossary \
glyph goal google gpu gradient grammar grant graph graphic graphics gray green grid ground \
group groups grow growth guard guess guest guide guideline guidelines gutter habit half hand \
handle handler hang happen happy hard hardware hash head header heading health hear heart \
heavy height hello helper hence here hex hidden hide hierarchy high highlight hint history \
hit hold home hook horizontal host hot hotkey hour house hover html http https hub huge \
human icon icons id idea ideal identical identifier identify identity idle ignore image \
images immediate immediately impact implement implementation imply import important improve \
improved improvement inbox include included includes including income incoming increase \
increment indeed index indicate indicator individual industry info information init initial \
initialize inline inner input inputs insert inside inspect inspector install installation \
installed instance instant instead instruct instruction instructions instrument integer \
integrate integrated integration intelligence intend intent interact interaction interactive \
interface internal international internet interpret interval intro introduce invalid invert \
invoke involve involved issue issues italic item items iterate itself java javascript job \
jobs join json jump keep key keyboard keybinding keybindings keys keyword kill kind kit \
known label labels lack lag land landing lang language languages large larger last late \
later latest launch layer layout lazy lead leader leaf leak learn least leave left legacy \
legal length less lesson letter level library license life lift light limit limited limits \
line linear link linked links linux list listen listener literal live load loader loading \
local locale localhost locate location lock locked log logger logging logic login logo \
logout logs long longer look lookup loop loose lose loss lost lot loud love low lower \
luma mac machine macro made magic mail main maintain major majority make manager manifest \
manual manually map mapped mapper mapping margin mark markdown marker market marketplace \
mask match matched matching material math matrix matter max maximum maybe mean meaning \
measure media median medium meet member memory menu merge message messages meta metadata \
meter method methods metric metrics micro middle might migrate migration mild mile minimal \
minimize minimum minor minus minute mirror miss missing mistype mix mixed mode model \
models modern modify module modules moment monitor month more morning most mostly mother \
motion mount mouse move movement movie multi multiple multiply mute mutual name named \
names namespace narrow native natural nature navigate navigation near nearly neat necessary \
need needed negative neighbor neither nest network neutral never new newer newly news next \
nice night node nodes noise none normal normalize normally north not note notebook notice \
notification notifications notify null number numbers numeric object objects observe \
obtain obvious occur ocr odd off offer office official offline offset often ok okay old \
older omit once one ongoing online only onto open opened opening operate operation operator \
opinion option optional options orange order ordered ordinary org organization organize \
origin original other others otherwise ought our out outcome outer outline output outside \
over overall overflow overlap overlay override overview own owner pack package packages \
pad padding page pages paid paint pair paired palette pan pane panel paper paragraph \
paragraphs parallel param parameter parameters parent parse parser part partial particular \
partner party pass passed password paste patch path paths pattern pause pay payment pdf \
peek peer pen pending people per percent percentage perfect perform performance perhaps \
period permanent permission permissions persist persistent person personal perspective phase \
phone photo phrase physical pick picker picture piece pill pin pinned pipe pipeline pixel \
pixels place placeholder plain plan plane platform play player please plenty plot plug \
plugin plugins plus png pocket point pointer points policy poll pool pop popup port \
portable portal portion portrait ports position positive possible post postgres potential \
power powerful powershell practice pre prefer preference preferences prefix prepare presence \
present presentation preserve preset presets press pretty prevent preview previous price \
primary prime print prior priority privacy private privilege pro probably problem problems \
procedure proceed process produce product production profile profit program progress \
project projects promise prompt proper properly property properties proportion propose \
protect protocol prototype prove provide provider providers proxy public publish pull \
pulse pure purple purpose push put python quality quantity quarter query queue quick \
quickly quiet quit quite quota quote radial radio radius raise random range rank rapid \
rare rate rather ratio raw reach react reaction read readable reader readme ready real \
really reason reasonable rebase rebuild recall receive recent recently recognize recommend \
recommended record recover recovery rect rectangle red redirect redo reduce refer reference \
references reflect refresh region register registry regular reject relate related relation \
relative relax release relevant reliable reload rely remain remark remember remote removal \
remove renamed rename render renderer reorder repair repeat replace reply report repo \
repository represent request requests require required requirement rescue research reserve \
reset resize resolve resource resources respect respond response rest restart restore \
restrict result results resume retain retry return reveal reverse review revision revoke \
reward rich right ring rise risk road roadmap robot robust role roll root rotate rough \
round route router routine row rows rule rules run runner running runtime rust safe safely \
safety said sale same sample sandbox satisfy save saved saving scale scan scene schedule \
schema scheme scope score screen screenshot screenshots script scroll sdk seal search \
season seat second secondary secret section secure security see seed seek seem segment \
select selection self sell semantic send sender senior sense sensitive sentence separate \
sequence serial series serious serve server service services session set setting settings \
settle setup seven several severe shadow shake shape share shared sheet shell shift shine \
ship short shortcut shortcuts shorter show shown shrink side sidebar sign signal signature \
silent silver similar simple simplify simply simulate single site situation six size \
sizes skeleton sketch skill skills skip slash sleep slice slide slight slightly slim slip \
slot slow slower small smaller smart smooth snap snapshot snippet soft software solid \
solution solve some somehow someone something sometimes somewhat somewhere soon sort sound \
source sources south space spacing span spare spark speak special specific specify speed \
spell spend sphere spin split sponsor spot spread spring sql square stable stack stage \
staged stand standard star start startup state statement static station stats status stay \
steady step steps stick sticky still stock stop storage store story straight strange \
strategy stream street strength stress stretch strict strike string strip stroke strong \
structure studio study stuff style styles sub subject submit subpixel subscribe subtle \
succeed success successful such sudden suffix suggest suggestion suit summary summer \
super support supported suppress sure surface surround survive suspect suspend swap swatch \
switch symbol symbols sync syntax system tab table tabs tag tags tail take talk tall tap \
tape target task tasks team tech technical technology tell temp template temporary ten \
tenant tend term terminal terms test testing tests text texture than thank that theme \
themes then theory there therefore these they thick thin thing things think third this \
thorough those though thought thread three threshold through throughout throw thumb \
thumbnail tick ticker ticket tidy tie tier tight tighten tile till time timeline timeout \
timer timestamp tiny tip title titles toast today toggle token tokens tolerance tomorrow \
tone too tool toolbar toolkit tools top topic total touch toward towards tower trace \
track tracker tracking trade traffic trail train training transaction transcript transfer \
transform transition translate translated translation translator transparent transport tray \
treat tree trend trial triangle trick trigger trim trip trouble true trust try tube tune \
turn tutorial tweak twelve twenty twice two type typed typescript typical typography ui \
ultimate unable uncheck unclear under undo unexpected unify union unique unit units \
universal universe unix unknown unless unlike unlock unmap unpin unread unsafe unsigned \
unstable until unused up upcoming update updated updates upgrade upload upon upper upright \
upsample upstream url usage use used useful user users using usual usually utility ux \
valid validate validation value values var variable variables variant variety various vary \
vector vendor verb verbose verify version vertical very via video view viewer viewport \
virtual visible visit visual visualize visualizer voice void volume vote wait waiting wake \
walk wall want warm warn warning wash waste watch water wave way ways weak wealth wear \
weather web webapp webhook website week weight welcome well west what whatever wheel when \
whenever where whereas wherever whether which while white who whole whom whose why wide \
wider widget width wild will win window windows wing winner wipe wire wisdom wish with \
within without witness wizard word words work workbook workflow working workspace world \
worry worse worst worth would wrap wrapper write writer writing wrong wrote xml yaml year \
yellow yes yesterday yet yield you young your yourself zero zone zoom";

const ACRONYMS: &[&str] = &[
    "AI", "UI", "UX", "ID", "API", "OCR", "URL", "URI", "CSS", "HTML", "HTTP", "HTTPS", "JSON",
    "YAML", "XML", "SQL", "SSH", "TLS", "SSL", "TCP", "UDP", "DNS", "CLI", "GUI", "SDK", "IDE",
    "OS", "CPU", "GPU", "RAM", "DPI", "PNG", "JPG", "JPEG", "SVG", "PDF", "RGB", "HEX", "HSL",
    "HSV", "PR", "CI", "CD", "QA", "LLM", "VLM", "ONNX", "WASM", "DOM", "IPC", "UUID", "JWT",
];

const PROTECTED_BRANDS: &[&str] = &[
    "github",
    "gitlab",
    "bitbucket",
    "typescript",
    "javascript",
    "dockmapper",
    "openrouter",
    "deepseek",
    "devtools",
    "vscode",
    "macos",
    "openai",
    "chatgpt",
    "anthropic",
    "claude",
    "gemini",
    "ollama",
    "tauri",
    "paddleocr",
    "youtube",
    "postgresql",
    "mongodb",
    "webpack",
    "nextjs",
    "reactjs",
    "nodejs",
    "excalidraw",
    "powershell",
    "markdown",
    "readme",
    "checklist",
    "screenshot",
    "screenshots",
    "clipboard",
    "localhost",
    "workflow",
    "workflows",
    "shortcuts",
    "guidelines",
    "developers",
    "capitalized",
    "contribution",
    "contributions",
    "description",
    "descriptions",
    "dashscope",
    "deepseek",
    "deepl",
    "antd",
    "vitest",
    "pnpm",
    "cargo",
    "rustc",
    "webview",
    "webview2",
];

fn word_costs() -> &'static HashMap<&'static str, f32> {
    static COSTS: OnceLock<HashMap<&'static str, f32>> = OnceLock::new();
    COSTS.get_or_init(|| {
        let mut map = HashMap::with_capacity(2048);
        for word in COMMON_AND_TECH_WORDS.split_whitespace() {
            map.insert(word, 3.6);
        }
        for word in HIGH_FREQ_WORDS.split_whitespace() {
            map.insert(word, 2.0);
        }
        for brand in PROTECTED_BRANDS {
            map.entry(*brand).or_insert(2.6);
        }
        map
    })
}

fn lookup_base_cost(lower: &str, original: &str) -> Option<f32> {
    let costs = word_costs();
    if lower.len() == 1 {
        return match original {
            "I" | "a" | "A" => Some(2.1),
            _ => None,
        };
    }
    if ACRONYMS.contains(&original) {
        return Some(2.2);
    }
    if let Some(&base) = costs.get(lower) {
        return Some(base);
    }
    // Lightweight regular English inflection matching (s/es/ed/ing/ly/er/est/ize/ized/ness/ment)
    let len = lower.len();
    if len >= 4 {
        if let Some(stem) = lower.strip_suffix("ies") {
            let mut candidate = String::with_capacity(stem.len() + 1);
            candidate.push_str(stem);
            candidate.push('y');
            if costs.contains_key(candidate.as_str()) {
                return Some(4.0);
            }
        }
        if let Some(stem) = lower.strip_suffix("ied") {
            let mut candidate = String::with_capacity(stem.len() + 1);
            candidate.push_str(stem);
            candidate.push('y');
            if costs.contains_key(candidate.as_str()) {
                return Some(4.0);
            }
        }
        for suffix in [
            "ing", "ed", "es", "s", "ly", "er", "est", "ness", "ment", "ized", "izes", "ize",
            "able", "ible", "al",
        ] {
            if let Some(stem) = lower.strip_suffix(suffix) {
                if stem.len() >= 3 {
                    if costs.contains_key(stem) {
                        return Some(4.0);
                    }
                    // Handle dropped silent 'e' (e.g. "saving" -> "save", "capitalized" -> "capitalize")
                    if matches!(suffix, "ing" | "ed" | "er" | "est" | "able" | "ible") {
                        let mut with_e = String::with_capacity(stem.len() + 1);
                        with_e.push_str(stem);
                        with_e.push('e');
                        if costs.contains_key(with_e.as_str()) {
                            return Some(4.0);
                        }
                    }
                    // Handle doubled final consonant (e.g. "running" -> "run", "stopped" -> "stop")
                    if matches!(suffix, "ing" | "ed" | "er" | "est") && stem.len() >= 4 {
                        let bytes = stem.as_bytes();
                        if bytes[bytes.len() - 1] == bytes[bytes.len() - 2]
                            && costs.contains_key(&stem[..stem.len() - 1])
                        {
                            return Some(4.1);
                        }
                    }
                }
            }
        }
    }
    None
}

fn is_two_part_camel_identifier(run: &str) -> bool {
    let bytes = run.as_bytes();
    if bytes.len() < 4 || !bytes[0].is_ascii_lowercase() {
        return false;
    }
    let mut transitions = 0usize;
    for pair in bytes.windows(2) {
        if pair[0].is_ascii_lowercase() && pair[1].is_ascii_uppercase() {
            transitions += 1;
        }
    }
    transitions == 1 && bytes.len() <= 24
}

fn segment_alpha_run(run: &str) -> String {
    let n = run.len();
    if n < 5 {
        return run.to_string();
    }
    let lower = run.to_ascii_lowercase();
    if lookup_base_cost(&lower, run).is_some() || is_two_part_camel_identifier(run) {
        return run.to_string();
    }

    const MAX_WORD_LEN: usize = 20;
    let mut dp = vec![f32::INFINITY; n + 1];
    let mut prev = vec![0usize; n + 1];
    let mut matched = vec![false; n + 1];
    dp[0] = 0.0;

    for i in 0..n {
        if !dp[i].is_finite() {
            continue;
        }
        let max_j = (i + MAX_WORD_LEN).min(n);
        for j in (i + 1)..=max_j {
            let slice_orig = &run[i..j];
            let slice_lower = &lower[i..j];
            let len = j - i;

            let (word_cost, is_known) =
                if let Some(base) = lookup_base_cost(slice_lower, slice_orig) {
                    // Slight preference for longer valid words prevents over-splitting compounds.
                    let length_bonus = (len.min(12) as f32) * 0.28;
                    let mut cost = (base - length_bonus).max(0.4);
                    // Natural capitalization bonus when an uppercase letter starts a segmented word
                    // (e.g., "The|tool", "Read|more", "the|Awesome", "is|AI").
                    if i > 0
                        && run.as_bytes()[i].is_ascii_uppercase()
                        && run.as_bytes()[i - 1].is_ascii_lowercase()
                    {
                        cost -= 0.45;
                    }
                    (cost, true)
                } else if len >= 3 {
                    // Unknown word fallback carries a heavy penalty so DP only splits when
                    // real dictionary words genuinely explain the glued run.
                    (7.8 + (len as f32) * 1.1, false)
                } else {
                    continue;
                };

            let candidate = dp[i] + word_cost;
            if candidate < dp[j] {
                dp[j] = candidate;
                prev[j] = i;
                matched[j] = is_known;
            }
        }
    }

    if !dp[n].is_finite() {
        return run.to_string();
    }

    let mut pieces = Vec::new();
    let mut known_chars = 0usize;
    let mut cursor = n;
    while cursor > 0 {
        let start = prev[cursor];
        if matched[cursor] {
            known_chars += cursor - start;
        }
        pieces.push(&run[start..cursor]);
        cursor = start;
    }
    pieces.reverse();

    if pieces.len() <= 1 {
        return run.to_string();
    }

    // Require strong dictionary coverage before inserting spaces so unknown proper nouns,
    // hashes, or product names are never randomly chopped up.
    let coverage = known_chars as f32 / n as f32;
    let min_coverage = if n >= 12 { 0.80 } else { 0.99 };
    if coverage < min_coverage {
        return run.to_string();
    }

    // Reject noisy splits made mostly of 2-letter fragments on short runs.
    let short_fragments = pieces.iter().filter(|p| p.len() <= 2).count();
    if pieces.len() == 2 && n <= 7 && short_fragments == 2 {
        return run.to_string();
    }

    pieces.join(" ")
}

fn looks_like_code_or_uri(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("www.")
        || lower.starts_with("file://")
        || token.contains('@')
        || token.contains("://")
        || token.contains('\\')
        || token.contains('_')
        || (token.contains('/') && token.len() > 4)
}

fn restore_token(token: &str) -> String {
    if token.is_empty() || looks_like_code_or_uri(token) {
        return token.to_string();
    }
    if !token.bytes().any(|b| b.is_ascii_alphabetic()) {
        return token.to_string();
    }

    let bytes = token.as_bytes();
    let mut out = String::with_capacity(token.len() + 8);
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx].is_ascii_alphabetic() {
            let start = idx;
            while idx < bytes.len() && bytes[idx].is_ascii_alphabetic() {
                idx += 1;
            }
            let run = &token[start..idx];
            out.push_str(&segment_alpha_run(run));
        } else {
            let ch = token[idx..].chars().next().unwrap();
            let next_idx = idx + ch.len_utf8();
            out.push(ch);
            // Restore missing space after `,` or `;` immediately followed by a letter (e.g. "short,clear")
            if matches!(ch, ',' | ';')
                && next_idx < bytes.len()
                && bytes[next_idx].is_ascii_alphabetic()
            {
                out.push(' ');
            }
            idx = next_idx;
        }
    }
    out
}

/// Restores missing spaces in glued English OCR text while preserving code identifiers,
/// URLs, file paths, CJK text, and already well-spaced words.
pub(crate) fn restore_english_spaces(text: &str) -> String {
    if !text.bytes().any(|b| b.is_ascii_alphabetic()) {
        return text.to_string();
    }
    text.split_whitespace()
        .map(restore_token)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::restore_english_spaces;

    #[test]
    fn restores_spaces_in_glued_english_checklist_and_ui_lines() {
        assert_eq!(
            restore_english_spaces("Ihavereadthecontributionguidelines"),
            "I have read the contribution guidelines"
        );
        assert_eq!(
            restore_english_spaces("ThetoolisAI-relatedandusefulfordevelopers"),
            "The tool is AI-related and useful for developers"
        );
        assert_eq!(
            restore_english_spaces("Ihaveaddedashort,cleardescriptionofthetool"),
            "I have added a short, clear description of the tool"
        );
        assert_eq!(
            restore_english_spaces("Thelinkisnotaduplicateofanexistingone"),
            "The link is not a duplicate of an existing one"
        );
        assert_eq!(
            restore_english_spaces("Thetitleofthelinkisproperlycapitalized"),
            "The title of the link is properly capitalized"
        );
        assert_eq!(
            restore_english_spaces("ThelinkfollowstheAwesome..."),
            "The link follows the Awesome..."
        );
        assert_eq!(restore_english_spaces("Readmore"), "Read more");
    }

    #[test]
    fn preserves_urls_paths_brands_camel_case_and_cjk_text() {
        assert_eq!(
            restore_english_spaces("https://openrouter.ai/api/v1"),
            "https://openrouter.ai/api/v1"
        );
        assert_eq!(
            restore_english_spaces("C:\\Users\\demo\\project_name"),
            "C:\\Users\\demo\\project_name"
        );
        assert_eq!(restore_english_spaces("DockMapper 截图"), "DockMapper 截图");
        assert_eq!(
            restore_english_spaces("GitHub TypeScript"),
            "GitHub TypeScript"
        );
        assert_eq!(
            restore_english_spaces("useState handleClick"),
            "useState handleClick"
        );
        assert_eq!(restore_english_spaces("hello_world"), "hello_world");
        assert_eq!(
            restore_english_spaces("Already properly spaced sentence."),
            "Already properly spaced sentence."
        );
    }
}
