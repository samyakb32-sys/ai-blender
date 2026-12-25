//! From writing to sounds: English by rules and a list of common words, Hindi in its own letters.

/// Words the rules would get wrong, and romanised Hindi.
const WORDS: &str = "a:AH|the:DH AH|of:AH V|to:T UW|and:AE N D|you:Y UW|your:Y AO R|yours:Y AO R Z|\
are:AA R|was:W AH Z|were:W ER|is:IH Z|his:HH IH Z|has:HH AE Z|as:AE Z|i:AY|im:AY M|he:HH IY|she:SH IY|\
we:W IY|me:M IY|be:B IY|they:DH EY|their:DH EH R|there:DH EH R|where:W EH R|here:HH IY R|what:W AA T|\
who:HH UW|whose:HH UW Z|whom:HH UW M|why:W AY|how:HH AW|one:W AH N|once:W AH N S|two:T UW|four:F AO R|\
eight:EY T|do:D UW|does:D AH Z|dont:D OW N T|done:D AH N|have:HH AE V|gone:G AO N|give:G IH V|\
live:L IH V|love:L AH V|above:AH B AH V|come:K AH M|some:S AH M|said:S EH D|says:S EH Z|any:EH N IY|\
many:M EH N IY|been:B IH N|friend:F R EH N D|could:K UH D|would:W UH D|should:SH UH D|people:P IY P AH L|\
because:B IH K AO Z|water:W AO T ER|mother:M AH DH ER|father:F AA DH ER|brother:B R AH DH ER|\
other:AH DH ER|another:AH N AH DH ER|nothing:N AH TH IH NG|something:S AH M TH IH NG|money:M AH N IY|\
month:M AH N TH|monday:M AH N D EY|only:OW N L IY|most:M OW S T|both:B OW TH|post:P OW S T|know:N OW|\
now:N AW|great:G R EY T|break:B R EY K|heart:HH AA R T|heard:HH ER D|earth:ER TH|early:ER L IY|\
learn:L ER N|again:AH G EH N|against:AH G EH N S T|very:V EH R IY|every:EH V R IY|ever:EH V ER|\
never:N EH V ER|seven:S EH V AH N|eleven:IH L EH V AH N|even:IY V AH N|hello:HH AH L OW|hi:HH AY|\
goodbye:G UH D B AY|please:P L IY Z|sorry:S AA R IY|sure:SH UH R|sugar:SH UH G ER|world:W ER L D|\
word:W ER D|work:W ER K|worry:W ER IY|beautiful:B Y UW T IH F AH L|business:B IH Z N AH S|busy:B IH Z IY|\
eye:AY|eyes:AY Z|own:OW N|move:M UW V|movie:M UW V IY|lose:L UW Z|shoe:SH UW|woman:W UH M AH N|\
women:W IH M AH N|put:P UH T|push:P UH SH|pull:P UH L|full:F UH L|blood:B L AH D|door:D AO R|\
floor:F L AO R|young:Y AH NG|touch:T AH CH|enough:IH N AH F|laugh:L AE F|though:DH OW|through:TH R UW|\
thought:TH AO T|today:T AH D EY|tomorrow:T AH M AA R OW|tonight:T AH N AY T|together:T AH G EH DH ER|\
listen:L IH S AH N|island:AY L AH N D|machine:M AH SH IY N|police:P AH L IY S|idea:AY D IY AH|\
real:R IY L|really:R IH L IY|area:EH R IY AH|animal:AE N AH M AH L|engine:EH N JH IH N|computer:K AH M P Y UW T ER|\
minute:M IH N AH T|science:S AY AH N S|quiet:K W AY AH T|being:B IY IH NG|going:G OW IH NG|\
doing:D UW IH NG|using:Y UW Z IH NG|use:Y UW Z|used:Y UW Z D|usual:Y UW ZH UW AH L|music:M Y UW Z IH K|\
human:HH Y UW M AH N|robot:R OW B AA T|open:OW P AH N|over:OW V ER|story:S T AO R IY|wow:W AW|\
ok:OW K EY|okay:OW K EY|oh:OW|yes:Y EH S|no:N OW|so:S OW|go:G OW|my:M AY|by:B AY|this:DH IH S|\
that:DH AE T|these:DH IY Z|those:DH OW Z|then:DH EH N|than:DH AE N|them:DH EH M|with:W IH DH|\
from:F R AH M|or:AO R|for:F AO R|about:AH B AW T|away:AH W EY|ago:AH G OW|color:K AH L ER|\
colour:K AH L ER|mr:M IH S T ER|mrs:M IH S IH Z|dr:D AA K T ER|blender:B L EH N D ER|\
namaste:N AH M AH S T EY|hai:HH EH|hain:HH EH N|kya:K Y AA|aap:AA P|main:M EY N|mein:M EY N|hoon:HH UW N|\
hun:HH UW N|kaise:K EH S EY|kaisa:K EH S AA|achha:AH CH AA|acha:AH CH AA|bhai:B AA IY|nahi:N AH HH IY|\
nahin:N AH HH IY N|mera:M EY R AA|meri:M EY R IY|tera:T EY R AA|tum:T UH M|hum:HH AH M|dost:D OW S T|\
yeh:Y EY|ye:Y EY|woh:W OW|kaam:K AA M|bahut:B AH HH UH T|shukriya:SH UH K R IY Y AA|dhanyavaad:D AH N Y AH V AA D|\
karo:K AH R OW|karna:K AH R N AA|raha:R AH HH AA|rahe:R AH HH EY|aur:AO R|kahan:K AH HH AA N|\
kyun:K Y UW N|chalo:CH AH L OW|theek:T IY K|bolo:B OW L OW|india:IH N D IY AH";

/// `left[letters]right=SOUNDS`, tried from the top. In left and right: `_` the word's edge,
/// `#` a vowel, `^` a consonant, `+` one of e, i, y; at the very left `*` a vowel anywhere before.
const RULES: &str =
    "_[a]b# _[a]g# _[a]w# _[a]l# _[a]r# _[a]cc _[a]pp _[a]tt _[a]ss _[a]nn _[a]ll=AH
[aa]=AA
[augh]=AO
[au] [aw]=AO
[air] [are]_=EH R
[ai] [ay]=EY
[arr]=AE R
w[ar]=AO R
[ar]=AA R
[alk]=AO K
[all]_=AO L
[al]t [al]d=AO L
*[able]_=AH B AH L
[able]_=EY B AH L
*[ate]_=EY T
*[age]_=IH JH
*[al]_=AH L
*[an]_=AH N
*[ant]_ *[ance]_=AH N T
[ange]=EY N JH
[a]tion [a]ste [a]cious=EY
[a]xes_=AE
[a]^e_ [a]^es_ [a]^ed_ [a]^er_ [a]^ing [a]^y_=EY
w[a]t w[a]s w[a]n=AA
*[a]_=AH
[a]=AE
[bb] [b]=B
m[b]_=
[ch]r [ch]l=K
[cia] [cio]=SH AH
[ck] [cc]=K
s[c]+=
[ch] [tch]=CH
[c]+=S
[c]=K
[dge]=JH
[dd] [d]=D
[eau]=OW
[ea]d_ [ea]th_ [ea]lth [ea]ther [ea]sure=EH
[ear]_=IY R
[eer]=IY R
[ear]=ER
[ea] [ee]=IY
[ei]gh=EY
c[ei]=IY
[ei]=IY
[ew]=UW
[eu]=Y UW
_[ey]=AY
[ey]_=IY
*t[ed]_ *d[ed]_=IH D
*[ed]_=D
*[er]_ *[er]s_ [er]^=ER
*[en]_ *[ent]_ *[ence]_=AH N
*[ely]_=L IY
*[el]_=AH L
*s[es]_ *ch[es]_ *sh[es]_ *x[es]_ *c[es]_ *g[es]_=IH Z
*[es]_=Z
*[e]_=
[e]^e_ [e]_=IY
_r[e]^# _d[e]^# _b[e]^#=IH
[e]=EH
[ff] [f]=F
_[gn] _[kn] _[pn]=N
[gg]=G
[gh]_ [gh]t=
[gh]=G
[gu]#=G
[g]e_ [g]es_ [g]ing_ [g]y [g]ia [g]io=JH
_[g]e _[g]i=JH
[g]=G
[h]_=
[h]=HH
[ign]_=AY N
[igh]=AY
[ild]_=AY L D
[ind]_=AY N D
[ie]nd=EH
[ie]_=AY
[ie]=IY
[ique]=IY K
[ir]e=AY
[ir]=ER
[i]xes_=IH
[i]^e_ [i]^es_ [i]^ed_ [i]^er_=AY
*[ing]_=IH NG
[i]o [i]a=IY
[i]_=IY
[i]=IH
[j]=JH
_k[n]=N
[kk] [k]=K
^[le]_=AH L
[ll] [l]=L
[mm] [m]=M
[ng]_ [ng]s_ [ng]^ [ng]ing=NG
[n]k [n]c_ [n]g=NG
[nn] [n]=N
[oa]=OW
[oi] [oy]=OY
[ook]=UH K
[oor]=AO R
[ood]_=UH D
[oo]=UW
[ought]=AO T
[ould]=UH D
[ous]_=AH S
[our]=AO R
[ou]=AW
[ow]_ [ow]s_ [ow]n_=OW
[ow]=AW
*[or]_=ER
w[or]=ER
[or]=AO R
[old]=OW L D
[oll]_=OW L
[o]xes_=AA
[o]^e_ [o]^es_ [o]^ed_ [o]^er_ [o]^ing=OW
*[on]_=AH N
[o]_ [oe]_=OW
[o]=AA
[ph]=F
[pp] [p]=P
[qu]=K W
[q]=K
_[wr] [rh] [rr] [r]=R
[sch]=S K
[sh]=SH
[sion]_=ZH AH N
[ssion]_=SH AH N
[ss]=S
#[s]e_ #[s]# #[s]_=Z
b[s]_ d[s]_ g[s]_ l[s]_ m[s]_ n[s]_ r[s]_ v[s]_ w[s]_=Z
[s]=S
[tion]=SH AH N
[ture]=CH ER
[tial] [tious]=SH AH
[th]er=DH
[th]=TH
[tt] [t]=T
[ui]=UW
[ur]=ER
[u]^e_ [u]^es_ [u]^ed_ [u]_=UW
c[u]^# m[u]^# h[u]^# f[u]^#=Y UW
_[u]^#=Y UW
q[u]=W
[u]=AH
[v]=V
_[who]=HH UW
[wh] [w]=W
_[x]=Z
[x]=K S
_[y]=Y
^[y]_=IY
[y]^e_=AY
^[y]=IH
[y]=Y
[zz] [z]=Z";

const VOWELS: [&str; 15] = [
    "AA", "AE", "AH", "AO", "AW", "AY", "EH", "ER", "EY", "IH", "IY", "OW", "OY", "UH", "UW",
];

pub(crate) fn is_vowel(sound: &str) -> bool {
    VOWELS.contains(&sound)
}

struct Rule {
    left: Vec<char>,
    core: Vec<char>,
    right: Vec<char>,
    sounds: Vec<&'static str>,
}

fn rules() -> &'static [Rule] {
    static ALL: std::sync::OnceLock<Vec<Rule>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| {
        let mut all = Vec::new();
        for line in RULES.lines() {
            let (forms, sounds) = line.split_once('=').unwrap_or((line, ""));
            for form in forms.split_whitespace() {
                let (left, rest) = form.split_once('[').unwrap_or(("", form));
                let (core, right) = rest.split_once(']').unwrap_or((rest, ""));
                all.push(Rule {
                    left: left.chars().collect(),
                    core: core.chars().collect(),
                    right: right.chars().collect(),
                    sounds: sounds.split_whitespace().collect(),
                });
            }
        }
        all
    })
}

fn vowel(c: char) -> bool {
    "aeiouy".contains(c)
}

/// Whether a letter (or the word's edge) is what a rule asks for.
fn fits(sign: char, c: Option<char>) -> bool {
    match (sign, c) {
        ('_', None) => true,
        ('#', Some(c)) => vowel(c),
        ('^', Some(c)) => !vowel(c),
        ('+', Some(c)) => "eiy".contains(c),
        (s, Some(c)) => s == c,
        _ => false,
    }
}

fn by_rules(word: &[char]) -> Vec<&'static str> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < word.len() {
        let rest = &word[at..];
        let rule = rules().iter().find(|r| {
            let (deep, left) = match r.left.split_first() {
                Some(('*', l)) => (true, l),
                _ => (false, &r.left[..]),
            };
            let before = |k: usize| at.checked_sub(k + 1).map(|i| word[i]);
            rest.starts_with(&r.core)
                && left
                    .iter()
                    .rev()
                    .enumerate()
                    .all(|(k, s)| fits(*s, before(k)))
                && (!deep || word[..at - left.len().min(at)].iter().any(|c| vowel(*c)))
                && (r.right.iter().enumerate())
                    .all(|(k, s)| fits(*s, rest.get(r.core.len() + k).copied()))
        });
        match rule {
            Some(r) => {
                out.extend(&r.sounds);
                at += r.core.len();
            }
            None => at += 1,
        }
    }
    out
}

/// Words of an English word: letters of an abbreviation, a number read out, or the word itself.
fn latin(word: &str) -> Vec<&'static str> {
    static LIST: std::sync::OnceLock<std::collections::HashMap<&str, Vec<&str>>> =
        std::sync::OnceLock::new();
    let list = LIST.get_or_init(|| {
        let each = WORDS.split('|').filter_map(|w| w.trim().split_once(':'));
        each.map(|(w, s)| (w, s.split_whitespace().collect()))
            .collect()
    });
    let known = |w: &str| list.get(w).cloned();
    let lower: String = word
        .chars()
        .flat_map(char::to_lowercase)
        .map(plain)
        .collect();
    if let Some(s) = known(&lower) {
        return s;
    }
    // "it's", "we'll", "they're": the word, then its end.
    if let Some((stem, end)) = lower.split_once('\'') {
        if end == "t" {
            // can't, isn't, won't
            let stem = stem.strip_suffix('n').unwrap_or(stem);
            let mut out = match stem {
                "wo" => vec!["W", "OW"],
                "ca" => vec!["K", "AE"],
                "do" => vec!["D", "OW"],
                s => latin(s),
            };
            if !matches!(stem, "wo" | "ca" | "do") {
                out.push("AH");
            }
            out.extend(["N", "T"]);
            return out;
        }
        let mut out = latin(stem);
        out.extend(match end {
            "s" => &["Z"][..],
            "m" => &["M"],
            "ll" => &["AH", "L"],
            "re" => &["ER"],
            "ve" => &["V"],
            "d" => &["D"],
            _ => &[],
        });
        return out;
    }
    let letters: Vec<char> = lower.chars().filter(char::is_ascii_alphabetic).collect();
    // The plural or past of a known word.
    if let Some(stem) = lower.strip_suffix('s').and_then(known) {
        return [stem, vec!["Z"]].concat();
    }
    let shouted = word.chars().count() <= 4 && word.chars().all(char::is_uppercase);
    if letters.len() == 1 || shouted || !letters.iter().any(|c| vowel(*c)) {
        return letters.iter().flat_map(|c| letter(*c)).copied().collect();
    }
    by_rules(&letters)
}

/// Letters with accents, as English would read them.
fn plain(c: char) -> char {
    match c {
        'à'..='å' | 'ā' | 'ă' => 'a',
        'è'..='ë' | 'ē' => 'e',
        'ì'..='ï' | 'ī' => 'i',
        'ò'..='ö' | 'ø' | 'ō' => 'o',
        'ù'..='ü' | 'ū' => 'u',
        'ñ' => 'n',
        'ç' => 's',
        'ß' => 's',
        '’' => '\'',
        c => c,
    }
}

/// The name of a letter.
fn letter(c: char) -> &'static [&'static str] {
    match c {
        'a' => &["EY"],
        'b' => &["B", "IY"],
        'c' => &["S", "IY"],
        'd' => &["D", "IY"],
        'e' => &["IY"],
        'f' => &["EH", "F"],
        'g' => &["JH", "IY"],
        'h' => &["EY", "CH"],
        'i' => &["AY"],
        'j' => &["JH", "EY"],
        'k' => &["K", "EY"],
        'l' => &["EH", "L"],
        'm' => &["EH", "M"],
        'n' => &["EH", "N"],
        'o' => &["OW"],
        'p' => &["P", "IY"],
        'q' => &["K", "Y", "UW"],
        'r' => &["AA", "R"],
        's' => &["EH", "S"],
        't' => &["T", "IY"],
        'u' => &["Y", "UW"],
        'v' => &["V", "IY"],
        'w' => &["D", "AH", "B", "AH", "L", "Y", "UW"],
        'x' => &["EH", "K", "S"],
        'y' => &["W", "AY"],
        'z' => &["Z", "IY"],
        _ => &[],
    }
}

/// A whole number in words.
fn number(n: u64) -> String {
    const SMALL: [&str; 20] = [
        "zero",
        "one",
        "two",
        "three",
        "four",
        "five",
        "six",
        "seven",
        "eight",
        "nine",
        "ten",
        "eleven",
        "twelve",
        "thirteen",
        "fourteen",
        "fifteen",
        "sixteen",
        "seventeen",
        "eighteen",
        "nineteen",
    ];
    const TENS: [&str; 10] = [
        "", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety",
    ];
    let more = |rest: u64| match rest {
        0 => String::new(),
        r => format!(" {}", number(r)),
    };
    match n {
        0..=19 => SMALL[n as usize].to_owned(),
        20..=99 => format!("{}{}", TENS[(n / 10) as usize], more(n % 10)),
        100..=999 => format!("{} hundred{}", SMALL[(n / 100) as usize], more(n % 100)),
        1000..=999_999 => format!("{} thousand{}", number(n / 1000), more(n % 1000)),
        _ => format!("{} million{}", number(n / 1_000_000), more(n % 1_000_000)),
    }
}

/// Hindi, Marathi, Nepali: each letter is a sound, and a consonant brings an `a` with it unless
/// a sign says otherwise. The `a` at a word's end, and between two spoken vowels, is silent.
fn devanagari(word: &str) -> Vec<&'static str> {
    #[derive(PartialEq, Clone, Copy)]
    enum Part {
        Consonant(&'static [&'static str]),
        Vowel(&'static str),
        /// The unwritten one.
        Own,
        Nasal,
    }
    let mut parts: Vec<Part> = Vec::new();
    for c in word.chars() {
        let consonant: &'static [&'static str] = match c {
            'क' | 'ख' | '\u{958}' | '\u{959}' => &["K"],
            'ग' | 'घ' | '\u{95a}' => &["G"],
            'ङ' => &["NG"],
            'च' | 'छ' => &["CH"],
            'ज' | 'झ' => &["JH"],
            '\u{95b}' => &["Z"],
            'ञ' | 'न' | 'ण' => &["N"],
            'ट' | 'ठ' | 'त' | 'थ' => &["T"],
            'ड' | 'ढ' | 'द' | 'ध' => &["D"],
            '\u{95c}' | '\u{95d}' | 'र' => &["R"],
            'प' => &["P"],
            'फ' | '\u{95e}' => &["F"],
            'ब' | 'भ' => &["B"],
            'म' => &["M"],
            'य' => &["Y"],
            'ल' | 'ळ' => &["L"],
            'व' => &["V"],
            'श' | 'ष' => &["SH"],
            'स' => &["S"],
            'ह' => &["HH"],
            _ => &[],
        };
        if !consonant.is_empty() {
            parts.extend([Part::Consonant(consonant), Part::Own]);
            continue;
        }
        let vowel = match c {
            'अ' => "AH",
            'आ' | 'ा' => "AA",
            'इ' | 'ि' => "IH",
            'ई' | 'ी' => "IY",
            'उ' | 'ु' => "UH",
            'ऊ' | 'ू' => "UW",
            'ए' | 'े' => "EY",
            'ऐ' | 'ै' => "EH",
            'ओ' | 'ो' => "OW",
            'औ' | 'ौ' | 'ऑ' | 'ॉ' => "AO",
            _ => "",
        };
        match c {
            // The small dot below turns one consonant into another.
            '\u{93c}' => {
                let last = parts
                    .iter_mut()
                    .rev()
                    .find(|p| matches!(p, Part::Consonant(_)));
                if let Some(Part::Consonant(s)) = last {
                    *s = match *s {
                        ["JH"] => &["Z"],
                        ["D"] => &["R"],
                        s => s,
                    };
                }
            }
            '्' => _ = parts.pop_if(|p| *p == Part::Own),
            'ृ' | 'ऋ' => {
                parts.pop_if(|p| *p == Part::Own);
                parts.extend([Part::Consonant(&["R"]), Part::Vowel("IH")]);
            }
            'ं' | 'ँ' => parts.push(Part::Nasal),
            _ if !vowel.is_empty() => {
                parts.pop_if(|p| *p == Part::Own);
                parts.push(Part::Vowel(vowel));
            }
            _ => {}
        }
    }
    let spoken = |p: &Part| matches!(p, Part::Vowel(_) | Part::Own);
    if parts.iter().filter(|p| spoken(p)).count() > 1 && parts.last() == Some(&Part::Own) {
        parts.pop();
    }
    let mut i = parts.len();
    while i > 2 {
        i -= 1;
        let cut = parts[i] == Part::Own
            && i + 2 < parts.len()
            && spoken(&parts[i - 2])
            && matches!(parts[i + 1], Part::Consonant(_))
            && matches!(parts[i + 2], Part::Vowel(_));
        if cut {
            parts.remove(i);
        }
    }
    let mut out: Vec<&'static str> = Vec::new();
    for (i, p) in parts.iter().enumerate() {
        match p {
            Part::Consonant(s) => out.extend(s.iter().copied()),
            Part::Vowel(v) => out.push(v),
            Part::Own => out.push("AH"),
            // Before a lip sound it is one itself.
            Part::Nasal => out.push(match parts.get(i + 1) {
                Some(Part::Consonant(["P" | "B" | "M" | "F"])) => "M",
                Some(Part::Consonant(["K" | "G"])) => "NG",
                _ => "N",
            }),
        }
    }
    out
}

/// The sounds of one word as it is written; empty if none of its letters is known.
pub(crate) fn word(w: &str) -> Vec<&'static str> {
    if w.chars().any(|c| ('\u{900}'..='\u{97f}').contains(&c)) {
        let digits: String = w
            .chars()
            .filter_map(|c| {
                let d = u32::from(c).checked_sub(0x966).filter(|d| *d < 10)?;
                char::from_digit(d, 10)
            })
            .collect();
        return if digits.is_empty() {
            devanagari(w)
        } else {
            word(&digits)
        };
    }
    if w.starts_with(|c: char| c.is_ascii_digit()) {
        let clean = w.replace(',', "");
        let (whole, part) = clean.split_once('.').unwrap_or((&clean, ""));
        let end = whole
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(whole.len());
        let (whole, tail) = whole.split_at(end);
        let mut out = Vec::new();
        let mut say = |s: &str| s.split(' ').for_each(|w| out.extend(latin(w)));
        match whole.parse::<u64>() {
            Ok(n) if n < 1_000_000_000 => say(&number(n)),
            _ => whole
                .chars()
                .filter_map(|c| c.to_digit(10))
                .for_each(|d| say(&number(d.into()))),
        }
        if part.starts_with(|c: char| c.is_ascii_digit()) {
            say("point");
            part.chars()
                .filter_map(|c| c.to_digit(10))
                .for_each(|d| say(&number(d.into())));
        }
        if !tail.is_empty() {
            say(&tail.to_uppercase());
        }
        return out;
    }
    latin(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_are_read_as_they_are_spoken() {
        for (w, want) in [
            ("hello", "HH AH L OW"),
            ("make", "M EY K"),
            ("making", "M EY K IH NG"),
            ("station", "S T EY SH AH N"),
            ("night", "N AY T"),
            ("happy", "HH AE P IY"),
            ("bread", "B R EH D"),
            ("singing", "S IH NG IH NG"),
            ("knee", "N IY"),
            ("cheese", "CH IY Z"),
            ("table", "T EY B AH L"),
            ("photo", "F AA T OW"),
            ("judge", "JH AH JH"),
            ("queen", "K W IY N"),
            ("picture", "P IH K CH ER"),
            ("walked", "W AO K D"),
            ("wanted", "W AA N T IH D"),
            ("boxes", "B AA K S IH Z"),
            ("it's", "IH T Z"),
            ("can't", "K AE N T"),
            ("don't", "D OW N T"),
            ("AI", "EY AY"),
            ("3D", "TH R IY D IY"),
            ("25", "T W EH N T IY F AY V"),
            ("2.5", "T UW P OY N T F AY V"),
            ("नमस्ते", "N AH M AH S T EY"),
            ("मेरा", "M EY R AA"),
            ("दोस्त", "D OW S T"),
            ("हिंदी", "HH IH N D IY"),
            ("काम", "K AA M"),
            ("करना", "K AH R N AA"),
            ("ज़रा", "Z AH R AA"),
            ("१०", "T EH N"),
        ] {
            assert_eq!(word(w).join(" "), want, "{w}");
        }
        assert!(word("世界").is_empty());
    }
}
