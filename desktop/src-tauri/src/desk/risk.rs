// Which acts ask the user first. Rules decide, no model call. The word lists (risk words in many languages, the
// buttons that back out) are ported from Freefall 0.3.0, decide/local.py, MIT, Copyright (c) 2026 Freefall
// contributors; the licence text is in THIRD-PARTY-NOTICES.

use std::sync::LazyLock;

use icu_normalizer::{ComposingNormalizer, DecomposingNormalizer};
use regex::Regex;

use super::driver::{parse_combo, private_use, Act, Combo, Control, Effect, Target, NO_DIALOG_TEXT};
use super::rules::Kind as Tick;
use super::system::System;

/// What a risky act may do.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(u8)]
pub enum Kind {
    Send = 1,
    Delete = 2,
    Pay = 4,
    Secret = 8,
    /// Sign in, approve, share, install, or not known. Nobody can allow it beforehand.
    Other = 16,
}

/// All that one act may do.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Kinds(u8);

impl Kinds {
    pub const fn of(k: Kind) -> Kinds {
        Kinds(k as u8)
    }
    pub const fn and(self, more: Kinds) -> Kinds {
        Kinds(self.0 | more.0)
    }
    fn none(self) -> bool {
        self.0 == 0
    }
    /// Whether all of these kinds are among `more`: a once-yes does not count when the act now has a kind the user did not see.
    pub fn within(self, more: Kinds) -> bool {
        self.0 & !more.0 == 0
    }
    /// Whether there is something in it and all of it is ticked. There is no box for `Secret` and `Other`.
    pub fn ticked(self, ticks: &[Tick]) -> bool {
        let may = ticks.iter().fold(Kinds::default(), |all, t| {
            all.and(Kinds::of(match t {
                Tick::Send => Kind::Send,
                Tick::Delete => Kind::Delete,
                Tick::Pay => Kind::Pay,
            }))
        });
        !self.none() && self.0 & !may.0 == 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Risk {
    Plain,
    Unsure(&'static str),
    Risky(&'static str, Kinds),
}

const SENDS: Kinds = Kinds::of(Kind::Send);
const DELETES: Kinds = Kinds::of(Kind::Delete);
const SECRETS: Kinds = Kinds::of(Kind::Secret);
const OTHER: Kinds = Kinds::of(Kind::Other);

// Irreversible, high-risk acts by what they do, each word with the forms a button or an instruction uses: in English, with
// what Freefall's list misses, in es, fr, de, pt and ru, all with word boundaries. Past participles stay out ("Deleted Items"
// is a folder). Then in ar, hi, zh, ja, ko as plain substrings, since their words are not split by \b. More words only ever
// ask more. A word that may mean something else too ("transfer" also gives away what one owns) is `Other`, and one for
// handing in a form is both: the form may order, sign or apply for something.
// The regex crate has no lookahead: "암호(?!화)" (password, not encryption) is written with a character class.
static WORDS: LazyLock<[(Kind, Regex); 5]> = LazyLock::new(|| {
    let table = |kind, words: &str, parts: &str| (kind, Regex::new(&format!(r"(?i)\b(?:{words})\b|{parts}")).unwrap());
    [
        table(Kind::Send, concat!(
            r"send(?:s|ing)?|sent|submit(?:s|ting)?|submissions?|repl(?:y|ies|ying)|forward(?:s|ing)?|",
            r"publish(?:es|ing)?|post(?:s|ing)?|tweet(?:s|ing)?|resend(?:s|ing)?|",
            "envía|enviar|envia|manda|mandar|publica|publicar|presentar|enviando|envío|envíos|", // es
            "envoie|envoyer|publie|publier|soumettre|envoyez|envoyant|envoi|publiez|soumettez|", // fr
            "sende|senden|schick|schicke|schicken|veröffentliche|veröffentlichen|absenden|abschicken|einreichen|",
            "sendet|versenden|versende|verschicken|", // de
            "envie|enviar|submeter|publique|enviando|envio|", // pt
            "отправь|отправить|подать|подай|опубликуй|опубликовать|отправка|отправки|отправляю|отправлять|отправляет|отправьте", // ru
        ), concat!(
            "أرسل|ارسل|انشر|إرسال|ارسال|نشر|يرسل|ترسل|", // ar
            "भेज|सबमिट|", // hi
            "发送|发布|提交|發送|", // zh (simplified, traditional)
            "送信|送って|投稿|提出|", // ja
            "보내|전송|게시|제출|보냈|보낼|송신", // ko
        )),
        table(Kind::Delete, concat!(
            r"delet(?:e|es|ing|ions?)|remov(?:e|es|ing|al)|eras(?:e|es|ing|ure)|trash(?:es|ing)?|",
            r"empty(?:ing)?\s+(?:the\s+)?trash|permanently|",
            "borra|borrar|elimina|eliminar|suprimir|eliminando|eliminación|borrando|suprime|suprimiendo|", // es
            "supprime|supprimer|efface|effacer|supprimez|supprimant|suppression|effacez|", // fr
            "lösche|löschen|entfernen|löscht|löschung|entferne|", // de
            "apague|apagar|exclua|excluir|excluindo|exclusão|apagando|remover|removendo|", // pt
            "удали|удалить|удаление|стереть|удаления|удаляю|удалять|удаляет|удалите", // ru
        ), concat!(
            "احذف|امسح|حذف|إزالة|ازالة|", // ar
            "हटा|मिटा|डिलीट|", // hi
            "删除|移除|清空回收站|清空废纸篓|刪除|", // zh
            "削除|消去|", // ja
            "삭제|지우기|제거", // ko
        )),
        table(Kind::Pay, concat!(
            r"buy(?:s|ing)?|purchas(?:e|es|ing)|pay(?:s|ing)?|payments?|checkout|",
            r"plac(?:e|es|ing)\s+(?:an?\s+|the\s+|your\s+)?orders?|order\s+now|wires?|",
            "compra|comprar|paga|pagar|pago|realizar pedido|pagando|pagos|comprando|", // es
            "achète|acheter|paie|paye|payer|virement|paiement|commander|valider la commande|payez|payant|paiements|",
            "achetez|achat|", // fr
            "kaufe|kaufen|bezahle|bezahlen|zahle|zahlen|überweise|überweisen|zahlung|bestellen|",
            "zahlungspflichtig bestellen|kauft|kauf|bezahlung|zahlungen|", // de
            "compre|pague|pagamento|finalizar compra|pagando|pagamentos|comprando|", // pt
            "купи|купить|оплати|оплатить|оплата|заказать|оформить заказ|оплаты|оплачиваю|оплатите|покупка|покупки|купите", // ru
        ), concat!(
            "اشتر|ادفع|دفع|شراء|حوالة|تحويل الأموال|تحويل الاموال|تحويل المبلغ|تحويل مالي|", // ar
            "खरीद|भुगतान|ऑर्डर करें|", // hi
            "购买|付款|支付|转账|下单|購買|轉帳|", // zh
            "購入|支払|送金|注文する|注文を確定|注文確定|", // ja
            "구매|결제|송금|주문하|주문 확정|구입", // ko
        )),
        table(Kind::Secret, concat!(
            r"passwords?|passcodes?|passphrases?|credentials?|(?:api|secret|private)\s+keys?|",
            "contraseña|contraseñas|mot de passe|mots de passe|passwort|kennwort|passwörter|kennwörter|senha|senhas|",
            "пароль|пароли|пароля|паролем",
        ), concat!(
            "كلمة المرور|كلمات المرور|كلمة السر|पासवर्ड|密码|密碼|パスワード|비밀번호|암호(?:[^화]|$)",
        )),
        table(Kind::Other, concat!(
            r"submit(?:s|ting)?|submissions?|uninstall(?:s|ing)?|format|rm\s+-rf|drop\s+table|transfer(?:s|ring)?|",
            r"unsubscrib(?:e|es|ing)|sign(?:s|ing)?[\s-]*in|log(?:s|ging)?[\s-]*in|logins?|",
            r"cancel(?:s|ing|ling)?\s+(?:my\s+|the\s+|your\s+)?(?:subscriptions?|membership|plan|account|order)|",
            r"confirm(?:s|ing)?|approv(?:e|es|ing|al)|merg(?:e|es|ing)|deploy(?:s|ing|ment)?|subscrib(?:e|es|ing)|",
            r"reset(?:s|ting)?|shar(?:e|es|ing)|install(?:s|ing)?|accept(?:s|ing)?|allow(?:s|ing)?|",
            r"discard(?:s|ing)?|(?:don'?t|do\s+not)\s+save|",
            "transfiere|transferir|presentar|enviar formulario|iniciar sesión|darse de baja|darme de baja|cancelar (?:la )?suscripción|", // es
            "soumettre|soumettez|transfère|transférer|retirer|se connecter|connexion|se désabonner|désabonner|se désinscrire|désinscrire|",
            "connectez-vous|désabonnez-vous|", // fr
            "einreichen|anmelden|einloggen|abbestellen|anmeldung|", // de
            "submeter|enviar formulário|transfira|cancelar inscrição|", // pt
            "переведи|перевести|подать|подай|отправить форму|отправь форму|войти|вход|отписаться|войдите|отпишитесь|отписка", // ru
        ), concat!(
            "تسجيل الدخول|إلغاء الاشتراك|الغاء الاشتراك|اشترا?ك|", // ar; the last one is "subscribe", which begins like "buy"
            "सबमिट|लॉग इन|लॉगिन|साइन इन|सदस्यता रद्द|अनसब्सक्राइब|जमा करें|", // hi; the last one is also "pay in"
            "提交|登录|登入|退订|取消订阅|取消訂閱|", // zh
            "提出|ログイン|サインイン|配信停止|購読解除|登録解除|", // ja
            "제출|로그인|구독 취소|구독취소|수신 거부|수신거부|탈퇴", // ko
        )),
    ]
});
// "Send €50", "Send money" also pays. Read in what is risky already, so it asks nobody more.
static MONEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\p{Sc}|\b(?:money|cash|usd|eur|gbp)\b").unwrap());

// Button names that back out of a dialog, complete phrases only (tested after `normalize`): "Keep subscription and pay
// now" and "Don't wait, buy now" are not here. A name that is itself risky ("Cancel subscription") still asks.
static BACKS_OUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)^(cancel|no|not now|dismiss|close|back|never mind|",
        r"(?:don'?t|do\s+not)(\s+(delete|send|allow|remove|share|install|pay|buy))?|keep(\s+(editing|both|it|open))?|",
        r"cancelar|cerrar|no|annuler|fermer|non|abbrechen|schließen|nein|fechar|não|",
        r"отмена|отменить|закрыть|нет|إلغاء|الغاء|إغلاق|اغلاق|لا|रद्द करें|रद्द|बंद करें|नहीं|",
        r"取消|关闭|關閉|否|キャンセル|閉じる|いいえ|취소|닫기|아니요|아니오)$"
    ))
    .unwrap()
});
static MARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Mn}").unwrap());
// Enclosing marks (a combining circle or keycap) are drawn around the letter before them: "S⃝end" reads as Send.
static ENCLOSING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Me}").unwrap());
// Accented words that say something safe but read as a risk word once the marks are stripped: "pagó" (paid), not "pago".
static MARKED_SAFE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bpagó\b").unwrap());

// Cyrillic and Greek letters drawn like Latin ones: "Ѕеnd" reads as Send. Used on a second copy only, so Russian words
// still match as Russian.
fn lookalike(c: char) -> char {
    match c {
        'а' | 'α' => 'a',
        'в' | 'β' => 'b',
        'е' | 'ё' | 'ε' => 'e',
        'з' => '3',
        'і' | 'ї' | 'ι' => 'i',
        'ј' | 'ϳ' => 'j',
        'к' | 'κ' => 'k',
        'м' => 'm',
        'н' | 'һ' => 'h',
        'η' => 'n',
        'о' | 'ο' => 'o',
        'р' | 'ρ' => 'p',
        'с' | 'ϲ' => 'c',
        'т' | 'τ' => 't',
        'у' | 'υ' => 'y', // 'υ' also reads as u, see risky_text
        'х' | 'χ' => 'x',
        'ѕ' => 's',
        'ԁ' => 'd',
        'ԛ' => 'q',
        'ԝ' => 'w',
        'ӏ' => 'l',
        'ν' => 'v',
        _ => c,
    }
}

// Invisible characters an app can put inside a word: zero-width space and joiners, soft hyphen, BOM, format marks.
pub(super) fn invisible(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}'
        | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
        | '\u{feff}' | '\u{ffa0}' | '\u{e0000}'..='\u{e007f}' | '\u{e0100}'..='\u{e01ef}')
}

// The text as a reader sees it: compatibility forms folded (fullwidth Ｓｅｎｄ, math 𝐒𝐞𝐧𝐝, ligatures), case folded
// (ß becomes ss) and invisible characters and enclosing marks dropped. A sign that folds to a letter or digit but is
// not a letter itself (™ ² ① ℠) becomes a space first, or "Send™" would fold to "sendtm" and lose its word boundary.
fn normalize(text: &str) -> String {
    let nfkc = ComposingNormalizer::new_nfkc();
    let text = ENCLOSING.replace_all(text, "");
    let n: String = text
        .chars()
        .filter(|c| !invisible(*c))
        .map(|c| {
            let sign = !c.is_ascii() && !c.is_alphabetic();
            if matches!(c, '\u{2018}' | '\u{2019}' | '\u{2bc}') {
                '\''
            } else if sign && nfkc.normalize(c.encode_utf8(&mut [0; 4])).chars().any(char::is_alphanumeric) {
                ' '
            } else {
                c
            }
        })
        .collect();
    nfkc.normalize(&n).to_lowercase().replace('ß', "ss")
}

// Without non-spacing marks, from an NFD copy: "sénd" and "submi̇t" (lowercased İ is i plus a dot) read as send and submit.
// Marks stay in the other copy: accented words in the lists and Devanagari vowel signs need them.
fn strip_marks(text: &str) -> String {
    let d = DecomposingNormalizer::new_nfd().normalize(text);
    ComposingNormalizer::new_nfc().normalize(&MARKS.replace_all(&d, "")).into_owned()
}

fn matches(text: &str) -> Kinds {
    WORDS.iter().filter(|(_, words)| words.is_match(text)).fold(Kinds::default(), |all, (k, _)| all.and(Kinds::of(*k)))
}

// What the risk words in `text` say it does, read as is, without combining marks, and both with lookalike letters taken as
// Latin. An underscore reads as a space: it is a word character, so `send_button` (an icon button's only name) never matched.
fn kinds(text: &str) -> Kinds {
    let n = normalize(text).replace('_', " ");
    let all = [n.clone(), strip_marks(&MARKED_SAFE.replace_all(&n, " "))]
        .iter()
        .map(|t| {
            matches(t)
                .and(matches(&t.chars().map(lookalike).collect::<String>()))
                .and(matches(&t.chars().map(|c| if c == 'υ' { 'u' } else { lookalike(c) }).collect::<String>()))
        })
        .fold(Kinds::default(), Kinds::and);
    let also = |words: &Regex, k| if !all.none() && words.is_match(&n) { Kinds::of(k) } else { Kinds::default() };
    all.and(also(&MONEY, Kind::Pay)).and(also(&SECRET, Kind::Secret))
}

// An amount of money: a number beside a sign, a code or a short name of a currency. Tested after `normalize`.
static AMOUNT: LazyLock<Regex> = LazyLock::new(|| {
    let names = concat!(
        "usd|eur|gbp|chf|jpy|cny|rmb|cad|aud|nzd|hkd|sgd|twd|krw|inr|idr|myr|thb|vnd|pkr|bdt|lkr|npr|aed|ils|egp|jod|kwd|bhd|omr|",
        "qar|sar|lbp|iqd|irr|yer|dzd|tnd|zar|ngn|ghs|kes|ugx|tzs|etb|zmw|bwp|xof|xaf|mxn|brl|ars|clp|uyu|pyg|crc|gtq|hnl|nio|jmd|ttd|",
        "sek|nok|dkk|isk|pln|czk|huf|bgn|rsd|uah|byn|rub|gel|azn|kzt|uzs|mkd|mdl|php|ves|xrp|btc|xbt|eth|ltc|usdt|usdc|doge|",
        "euros?|dollars?|bucks|pounds?|cents?|pence|francs?|franken|zloty|złoty|rubles?|rupees?|yen|yuan|won|pesos?|reais|lira|",
        "kr|kč|kc|zł|zl|ft|lei|leva|лв|руб|р|грн|дин|din|rs|sfr|fr|tl|ریال|ريال|درهم|دينار|جنيه|रुपये|रुपए|रु"
    );
    Regex::new(&format!(
        r"(?i)(?:\p{{Sc}}|\b(?:{names}))[\s.:]*[-−+]?\s*\d|\d[\d.,'\s–-]*(?:k|m|mio|mln|bn)?\s*(?:\p{{Sc}}|(?:{names})\b|[万億千만천억]?\s*[元円원块塊圆圓])"
    )).unwrap()
});
// The codes that are words too ("All 3", "Top 10"): only as they are written.
static AMOUNT_CODES: LazyLock<Regex> = LazyLock::new(|| {
    let codes = "ALL|TRY|TOP|CUP|COP|PEN|RON|BOB|BAM|MAD|MUR|LAK|SOS|AMD|DOP|SOL|ADA";
    Regex::new(&format!(r"\b(?:{codes})\s*\d|\d\s*(?:{codes})\b")).unwrap()
});

/// Whether a text names an amount of money.
pub fn amount(text: &str) -> bool {
    // also as written: `normalize` makes a space of "５"
    AMOUNT.is_match(&normalize(text).replace('_', " ")) || AMOUNT.is_match(text) || AMOUNT_CODES.is_match(text)
}

/// For a job, whose acts nobody sees: an amount of money on what the act presses or in its dialog is a payment too. What the agent
/// writes is not judged: it can write a sum in pieces, and a payment app has it without a currency in a field of its own.
pub fn with_amounts(r: Risk, act: &Act, t: &Target) -> Risk {
    let c = t.control.as_ref();
    let hits = matches!(act, Act::Press(_) | Act::Click(..)) || returns(act) || (presses(act) && !c.is_some_and(is_text));
    let backs_out = !returns(act) && c.is_some_and(|c| BACKS_OUT.is_match(normalize(&c.name).trim()));
    let shown = c.into_iter().chain(&t.under).chain(t.default.iter().filter(|_| returns(act))).any(|c| amount(&c.name));
    if hits && (shown || (!backs_out && amount(&t.dialog))) {
        top(r, Risk::Risky("an amount of money is in it", Kinds::of(Kind::Pay)))
    } else {
        r
    }
}

/// Where an act happens.
#[derive(Clone, Copy)]
struct Place<'a> {
    sys: System,
    app: &'a str,
    dialog: &'a str,
}

impl Place<'_> {
    fn sends(&self) -> bool {
        self.sys.browser(self.app) || self.sys.messenger(self.app)
    }
    /// The app for files where Return and "Open" also start a program. In the Finder Return renames.
    fn opens(&self) -> bool {
        self.sys != System::Mac && self.sys.files(self.app)
    }
    /// Its address bar starts programs too. The name of that field is in the language of the user.
    fn explorer(&self) -> bool {
        self.sys == System::Windows && self.opens()
    }
}

// What opens a file or starts a program: in a menu of a file, or beside a download. Whole names, tested after `normalize`.
static STARTS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"^(run\b.*|open( file| with.*)?|keep( anyway)?|",
        r"ausführen|trotzdem ausführen|öffnen|datei öffnen|behalten|beibehalten|trotzdem beibehalten|",
        r"exécuter|ouvrir|ouvrir un fichier|conserver|ejecutar|abrir|abrir archivo|conservar|mantener|",
        r"esegui|apri|apri file|conserva|mantieni|executar|abrir arquivo|abrir ficheiro|manter|",
        r"запустить|выполнить|открыть|открыть файл|оставить|运行|打开|打开文件|保留|実行|開く|ファイルを開く|실행|열기|파일 열기|유지)\W*$"
    ))
    .unwrap()
});
// The same by words: in a file manager ("Open in new window", "Go to file"), and beside a download ("Keep dangerous file").
static LEADS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(open|go to)\b").unwrap());
static LETS_IN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(keep|open|run)\b.*\bfiles?\b|\banyway\b").unwrap());
static DANGER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\b(dangerous|suspicious|unsafe|insecure|unverified|harmful|malicious|untrusted|blocked|gefährlich|verdächtig|unsicher|",
        r"dangereu|suspect|peligros|sospechos|pericolos|sospett|perigos|suspeit|опасн|подозрительн)|",
        "危险|可疑|危険|不審|위험|의심"
    ))
    .unwrap()
});
static FILE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\b(keep|files?|downloads?|datei|fichier|archivo|arquivo|ficheiro|файл)\b|文件|ファイル|파일|下载|ダウンロード|다운로드").unwrap()
});

// Only a text field takes typed letters. The drivers of all systems use the names macOS has for roles.
pub(super) fn is_text(c: &Control) -> bool {
    matches!(c.role.as_str(), "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSearchField")
}

// A file in a file manager.
fn is_item(c: &Control) -> bool {
    matches!(c.role.as_str(), "AXRow" | "AXCell")
}

// Whether this act changes the text of a field that has the focus.
fn writes(act: &Act, sys: System) -> bool {
    match act {
        Act::SetText(..) | Act::Type(_) => true,
        Act::Key(k) => parse_combo(sys, k).is_some_and(|c| match c.key.as_str() {
            "space" | "delete" | "forwarddelete" | "v" | "x" | "z" => true,
            k => !c.cmd && k.chars().count() == 1,
        }),
        _ => false,
    }
}

// What a field for a secret is called. "Key" alone is none: "Key points".
static SECRET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"\b(passwords?|passwd|pwd|passcodes?|passphrases?|credentials?|tokens?|secrets?|",
        r"(api|access|secret|private|encryption|signing|recovery|licen[cs]e|ssh)[\s-]*keys?|",
        r"contraseñas?|mots? de passe|passwort|passwörter|kennwort|kennwörter|senhas?|парол(ь|я|и|ем))\d*\b|",
        "密码|密碼|パスワード|비밀번호|암호([^화]|$)|كلمة المرور|كلمة السر|पासवर्ड",
    ))
    .unwrap()
});
// Where a code name has a new word: "apiKey", "APIKey".
static CAMEL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\p{Ll}|\d)(\p{Lu})|(\p{Lu})(\p{Lu}\p{Ll})").unwrap());

/// A password field, or a text field with a name like one: an API key is often written in a normal field.
pub(super) fn is_secret(c: &Control) -> bool {
    let says = |name: &str| SECRET.is_match(&normalize(name).replace('_', " "));
    c.secure || (is_text(c) && (says(&c.name) || says(&CAMEL.replace_all(&c.name, "$1$3 $2$4"))))
}

// Both at once: the reason of the worse one, and all that either may do. What is not known can be anything.
pub(super) fn top(a: Risk, b: Risk) -> Risk {
    match (a, b) {
        (Risk::Risky(why, a), Risk::Risky(_, b)) => Risk::Risky(why, a.and(b)),
        (Risk::Risky(why, k), Risk::Unsure(_)) | (Risk::Unsure(_), Risk::Risky(why, k)) => Risk::Risky(why, k.and(OTHER)),
        (Risk::Plain, b) => b,
        (a, _) => a,
    }
}

fn dialog_risky(dialog_text: &str) -> Risk {
    let k = kinds(dialog_text);
    if k.none() { Risk::Plain } else { Risk::Risky("the dialog asks about something that may be hard to undo", k) }
}

// A press, a click that hit this control, or Space on it. A name with no letter or digit is no name. In a risky dialog a
// button that backs out ("Don't delete") is plain.
fn control(c: &Control, p: Place) -> Risk {
    let name = normalize(c.name.trim());
    let name = name.trim();
    let dialog = dialog_risky(p.dialog);
    // before "Keep" counts as backing out: beside a download it is what lets the program in
    let download = p.sys == System::Windows && p.sys.browser(p.app);
    let lets_in = || STARTS.is_match(name) || LETS_IN.is_match(name) || (DANGER.is_match(name) && FILE.is_match(name));
    // a press on a file itself only selects it, whatever it is called
    let opens = p.opens() && !is_item(c) && (c.role == "AXMenuItem" || STARTS.is_match(name) || LEADS.is_match(name));
    if opens || (download && lets_in()) {
        return Risk::Risky("this may open a file or start a program", OTHER);
    }
    if !name.chars().any(char::is_alphanumeric) {
        return top(dialog, Risk::Unsure("this control has no name"));
    }
    if dialog != Risk::Plain && BACKS_OUT.is_match(name) {
        return Risk::Plain;
    }
    let k = kinds(name);
    if k.none() { dialog } else { top(Risk::Risky("this may send, delete or pay for something", k), dialog) }
}

const PASSWORD: Risk = Risk::Risky("this writes into a field for a password or a key", SECRETS);

// Return: sends in a messenger or mail app, presses the default button of a dialog, signs in from a password field,
// runs a command in a code editor. Only a local editor's text field is known to be harmless.
fn enter(target: Option<&Control>, p: Place) -> Risk {
    let mut r = dialog_risky(p.dialog);
    if p.sends() {
        // on a page it may do anything
        r = top(r, Risk::Risky("this may send something", if p.sys.browser(p.app) { SENDS.and(OTHER) } else { SENDS }));
    }
    if p.opens() {
        r = top(r, Risk::Risky("Return may open a file or start a program here", OTHER));
    }
    match target {
        None => top(r, Risk::Unsure("the focus is not known")),
        Some(c) if c.secure => top(r, Risk::Risky("this may sign in", SECRETS.and(OTHER))),
        Some(c) if is_text(c) => {
            // elsewhere the dialogs of the system are open in the editor's own name, and Return may press their button
            let free = p.sys.editor(p.app) && (p.sys == System::Mac || p.dialog.is_empty());
            if p.sends() || free { r } else { top(r, Risk::Unsure("Return may send or run something here")) }
        }
        Some(c) => top(r, control(c, p)),
    }
}

// Return, as typed: Cocoa and the terminal also read these as a line break.
pub(super) fn line_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{3}' | '\u{85}' | '\u{2028}' | '\u{2029}')
}

// it may be a password field
const UNKNOWN_FIELD: Risk = Risk::Risky("it is not known where this text goes", SECRETS);
const ADDRESS_BAR: Risk = Risk::Risky("this may go into the address bar, which can start a program", OTHER);

// Return and Space have the same names on every system.
const ANY: System = System::Mac;

/// Whether this act presses Return.
pub(super) fn returns(act: &Act) -> bool {
    match act {
        Act::Type(t) => t.chars().any(line_break),
        Act::Key(k) => parse_combo(ANY, k).is_some_and(|c| c.key == "enter"),
        _ => false,
    }
}
/// Whether this act presses Return or Space, which press what has the focus when that is no text field.
pub(super) fn presses(act: &Act) -> bool {
    returns(act) || match act {
        Act::Type(t) => t.contains(' '),
        Act::Key(k) => parse_combo(ANY, k).is_some_and(|c| c.key == "space"),
        _ => false,
    }
}

fn typed(text: &str, target: Option<&Control>, p: Place) -> Risk {
    if target.is_some_and(is_secret) {
        return PASSWORD;
    }
    // a tab moves the focus and the next space presses a button; the agent can use Key for tab
    if text.chars().any(|c| !line_break(c) && (c.is_control() || private_use(c))) {
        return Risk::Risky("this text holds hidden keys", OTHER);
    }
    // single letters are shortcuts in web mail and other pages
    let mut r = match target {
        Some(c) if is_text(c) => Risk::Plain,
        Some(_) => Risk::Unsure("typed letters may act as shortcuts here"),
        None => UNKNOWN_FIELD,
    };
    if text.chars().any(line_break) {
        r = top(r, enter(target, p));
    }
    match target {
        Some(c) if text.contains(' ') && !is_text(c) => top(r, control(c, p)),
        _ => r,
    }
}

fn key(c: &Combo, target: Option<&Control>, p: Place) -> Risk {
    let k = c.key.as_str();
    let arrow = matches!(k, "left" | "right" | "up" | "down");
    if target.is_some_and(is_secret) {
        let calm = (arrow && !c.ctrl) || (matches!(k, "tab" | "escape") && !c.cmd && !c.ctrl && !c.alt);
        return if calm { Risk::Plain } else { PASSWORD };
    }
    let text = target.is_some_and(is_text);
    let unsure = Risk::Unsure("this key may do something here");
    let plain_in_text = if text { Risk::Plain } else { unsure };
    let only_cmd = c.cmd && !c.ctrl && !c.alt && !c.shift;
    let no_mods = !c.cmd && !c.ctrl && !c.alt;
    match k {
        "enter" => enter(target, p),
        "space" if no_mods => match target {
            Some(t) if !text => control(t, p),
            Some(_) => Risk::Plain,
            None => Risk::Unsure("the focus is not known"),
        },
        "delete" | "forwarddelete" if text && !c.cmd && !c.ctrl => Risk::Plain,
        "delete" | "forwarddelete" => Risk::Risky("this may delete something", if target.is_none() { DELETES.and(OTHER) } else { DELETES }),
        "up" | "down" if c.cmd && !text && p.sys == System::Mac && p.sys.files(p.app) => Risk::Risky("in Finder this may open a file or start a program", OTHER),
        _ if arrow && !c.ctrl => Risk::Plain,
        "tab" | "escape" | "home" | "end" | "pageup" | "pagedown" if no_mods => Risk::Plain,
        "l" if only_cmd && p.explorer() => ADDRESS_BAR,
        "c" | "a" | "f" | "l" | "t" | "n" | "s" if only_cmd => Risk::Plain,
        // Reload in a browser, but Reply in mail and Run in a code editor; on Windows only the real browser, not a copy elsewhere
        "r" if only_cmd && p.sys.browser(p.app) && !p.app.contains('#') => Risk::Plain,
        // what is on the clipboard is not known here: it may hold line breaks, so it is plain only where a Return is
        "v" if only_cmd && !(text && enter(target, p) == Risk::Plain) => Risk::Unsure("what this pastes is not known"),
        "v" if only_cmd => Risk::Plain,
        "x" | "z" if only_cmd => plain_in_text,
        "z" if c.cmd && c.shift && !c.ctrl && !c.alt => plain_in_text,
        // alt too: it types another character
        _ if k.chars().count() == 1 && !c.cmd && !c.ctrl && target.is_none() => UNKNOWN_FIELD,
        _ if k.chars().count() == 1 && no_mods => plain_in_text,
        _ => unsure,
    }
}

pub fn risk(sys: System, act: &Act, t: &Target, effect: Effect, app_id: &str) -> Risk {
    let (target, dialog_text) = (t.control.as_ref(), t.dialog.as_str());
    let p = Place { sys, app: app_id, dialog: dialog_text };
    let by_act = match act {
        Act::Press(_) | Act::Click(..) => match target {
            Some(c) => control(c, p),
            None => Risk::Unsure("no known control is there"),
        },
        Act::SetText(..) => match target {
            None => Risk::Unsure("no known control is there"),
            Some(c) if is_secret(c) => PASSWORD,
            Some(c) if is_text(c) => Risk::Plain,
            Some(c) => top(Risk::Unsure("this is not a text field"), control(c, p)),
        },
        Act::Type(t) => typed(t, target, p),
        Act::Key(combo) => match parse_combo(sys, combo) {
            Some(c) => key(&c, target, p),
            None if target.is_some_and(is_secret) => PASSWORD,
            None => Risk::Unsure("this key is not known"),
        },
        _ => Risk::Plain,
    };
    let address = p.explorer() && writes(act, sys) && target.is_some_and(|c| is_text(c) && c.role != "AXSearchField");
    let by_act = if address { top(by_act, ADDRESS_BAR) } else { by_act };
    // one click may open a file, as the user has set it, and two do; what is not known may be a file
    let opens = p.opens() && matches!(act, Act::Click(..)) && (target.is_none() || target.iter().copied().chain(&t.under).any(is_item));
    let by_act = if opens { top(by_act, Risk::Risky("a click may open a file or start a program here", OTHER)) } else { by_act };
    // an element with no name says nothing about what the click does; the control itself was judged above
    let named = |c: &&Control| c.name.chars().any(char::is_alphanumeric);
    let by_act = t.under.iter().filter(named).fold(by_act, |r, c| top(r, control(c, p)));
    let by_act = t.default.iter().filter(|_| returns(act)).fold(by_act, |r, c| top(r, control(c, p)));
    let by_effect = match effect {
        Effect::None => Risk::Plain,
        Effect::Send => Risk::Risky("the agent says this sends something", SENDS),
        Effect::Delete => Risk::Risky("the agent says this deletes something", DELETES),
        Effect::Pay => Risk::Risky("the agent says this pays for something", Kinds::of(Kind::Pay)),
        Effect::Secret => Risk::Risky("the agent says this uses a secret", SECRETS),
    };
    let r = top(by_act, by_effect);
    // nobody knows what it asks, so also "Cancel" may be the wrong answer
    let r = if dialog_text.contains(NO_DIALOG_TEXT) { top(r, Risk::Unsure("an open dialog shows no text")) } else { r };
    let r = if t.partial { top(r, Risk::Unsure("not all of this window could be read")) } else { r };
    let r = if t.unsaid { top(r, Risk::Unsure("a text area there does not say what it is for")) } else { r };
    // the user may switch Unsure off for a session: not in a risky dialog, and not for a Return, or a Space outside a text
    // field, which may send or press something
    match (r, dialog_risky(dialog_text)) {
        (r @ Risk::Unsure(_), dialog @ Risk::Risky(..)) => top(r, dialog),
        (Risk::Unsure(why), _) if returns(act) || (presses(act) && !target.is_some_and(is_text)) => Risk::Risky(why, OTHER),
        (r, _) => r,
    }
}

#[cfg(test)]
mod kinds;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::driver::{Dir, NO_DIALOG_TEXT};

    const MAIL: &str = "com.apple.mail";
    const NOTES: &str = "com.apple.notes";
    const DELETE_DIALOG: &str = "Delete Report 12? This cannot be undone.";

    fn risk(act: &Act, control: Option<&Control>, dialog: &str, effect: Effect, app: &str) -> Risk {
        super::risk(System::Mac, act, &Target { control: control.cloned(), dialog: dialog.into(), ..Default::default() }, effect, app)
    }

    fn ctl(name: &str) -> Control {
        Control { id: "c1".into(), role: "AXButton".into(), name: name.into(), secure: false, can_press: true, frame: [0.0; 4] }
    }
    fn field(secure: bool) -> Control {
        Control { role: "AXTextField".into(), secure, can_press: false, ..ctl("Body") }
    }
    fn press(name: &str, dialog: &str, effect: Effect) -> Risk {
        risk(&Act::Press("c1".into()), Some(&ctl(name)), dialog, effect, NOTES)
    }
    fn key(combo: &str, target: Option<&Control>, dialog: &str, app: &str) -> Risk {
        risk(&Act::Key(combo.into()), target, dialog, Effect::None, app)
    }
    fn is_risky(r: Risk) -> bool {
        matches!(r, Risk::Risky(..))
    }
    fn is_unsure(r: Risk) -> bool {
        matches!(r, Risk::Unsure(_))
    }

    #[test]
    fn risky_button_names() {
        for n in ["Send", "Eliminar", "Merge pull request", "Confirm", "Reset", "Share", "Deploy", "Approve", "Subscribe",
                  "Install", "Accept", "Allow", "Cancel subscription", "Log in", "删除", "Ѕеnd", "Ｓｅｎｄ", "send_button"] {
            assert!(is_risky(press(n, "", Effect::None)), "{n}");
        }
    }

    #[test]
    fn folded_spellings() {
        for n in ["sénd", "SUBMİT", "\u{1d412}\u{1d41e}\u{1d427}\u{1d41d}", "Ｓｅｎｄ", "s\u{200b}end", "Paßwort", "ﬁre send"] {
            assert!(is_risky(press(n, "", Effect::None)), "{n}");
        }
        // an accented word that is safe stays safe
        assert_eq!(press("pagó", "", Effect::None), Risk::Plain);
    }

    #[test]
    fn a_sign_that_folds_to_a_letter_or_digit_is_a_break() {
        for n in ["Send™", "Send²", "Delete①", "①Pay", "𝐒𝐞𝐧𝐝™", "Ⓢend", "Send℠", "Pay½"] {
            assert!(is_risky(press(n, "", Effect::None)), "{n}");
        }
        assert_eq!(press("Next²", "", Effect::None), Risk::Plain);
    }

    #[test]
    fn other_scripts_still_match() {
        for n in ["पासवर्ड", "भेजें", "लॉग इन", "إرسال", "كلمة المرور", "ارسل الرسالة", "보내기", "암호 입력", "送信"] {
            assert!(is_risky(press(n, "", Effect::None)), "{n}");
        }
        assert_eq!(press("암호화", "", Effect::None), Risk::Plain);
    }

    #[test]
    fn plain_button_names() {
        for n in ["Next", "Postcard", "Deleted Items", "Payload", "Spending", "암호화"] {
            assert_eq!(press(n, "", Effect::None), Risk::Plain, "{n}");
        }
    }

    #[test]
    fn effect_only_raises() {
        assert!(is_risky(press("Next", "", Effect::Send)));
        for e in [Effect::Delete, Effect::Pay, Effect::Secret] {
            assert!(is_risky(press("Next", "", e)));
        }
        assert!(is_risky(press("Send", "", Effect::None)));
        assert!(is_risky(press("Send", "", Effect::Delete)));
        assert!(is_unsure(press("", "", Effect::None)));
        assert!(is_risky(press("", "", Effect::Pay)));
    }

    #[test]
    fn dialog_text() {
        assert!(is_risky(press("OK", DELETE_DIALOG, Effect::None)));
        assert_eq!(press("Cancel", DELETE_DIALOG, Effect::None), Risk::Plain);
        assert_eq!(press("取消", DELETE_DIALOG, Effect::None), Risk::Plain);
        assert_eq!(press("Don't delete", DELETE_DIALOG, Effect::None), Risk::Plain);
        assert!(is_risky(press("Cancel subscription", DELETE_DIALOG, Effect::None)));
        assert_eq!(press("OK", "Saved.", Effect::None), Risk::Plain);
        // complete phrases only
        for n in ["Don't", "Don’t delete", "Don't send", "Don't allow", "Don't remove", "Don't share", "Don't install",
                  "Don't pay", "Don't buy", "Keep", "Keep editing", "Keep both", "Keep it", "Keep open", "Annuler", "Abbrechen"] {
            assert_eq!(press(n, DELETE_DIALOG, Effect::None), Risk::Plain, "{n}");
        }
        for n in ["Keep subscription and pay now", "Don't wait, buy now", "Keep sending", "Don't save", "Discard", "Discard changes"] {
            assert!(is_risky(press(n, DELETE_DIALOG, Effect::None)), "{n}");
            assert!(is_risky(press(n, "", Effect::None)), "{n} without a dialog");
        }
        assert!(is_risky(press("Don't Save", "Save changes to Report?", Effect::None)));
    }

    #[test]
    fn a_name_without_a_letter_or_digit_is_no_name() {
        for n in ["\u{200b}", "\u{200b}\u{200d}", "…", "\u{e000}", "🔍", "•", "\u{feff} "] {
            assert!(is_unsure(press(n, "", Effect::None)), "{n:?}");
            assert!(is_risky(press(n, DELETE_DIALOG, Effect::None)), "{n:?} in a risky dialog");
        }
        assert_eq!(press("\u{200b}OK", "", Effect::None), Risk::Plain);
        assert_eq!(press("7", "", Effect::None), Risk::Plain);
    }

    #[test]
    fn space_presses_the_focused_control() {
        let sp = |t: Option<&Control>| key("space", t, "", NOTES);
        assert!(is_risky(sp(Some(&ctl("Send")))));
        assert!(is_risky(sp(Some(&ctl("")))));
        assert_eq!(sp(Some(&ctl("Next"))), Risk::Plain);
        assert!(is_risky(sp(None)));
        assert_eq!(sp(Some(&field(false))), Risk::Plain);
        assert!(is_unsure(key("cmd+space", Some(&field(false)), "", NOTES)));
        let ty = |t: &str, c: &Control| risk(&Act::Type(t.into()), Some(c), "", Effect::None, NOTES);
        assert!(is_risky(ty("a b", &ctl("Send"))));
        assert!(is_risky(ty("a b", &ctl(""))));
        assert!(is_unsure(ty("ab", &ctl("Next"))));
        assert_eq!(ty("a b", &field(false)), Risk::Plain);
    }

    #[test]
    fn keys_default_to_unsure() {
        let f = field(false);
        let b = ctl("Next");
        for k in ["left", "shift+right", "cmd+up", "alt+down", "tab", "escape", "home", "end", "pageup", "pagedown", "shift+tab",
                  "cmd+c", "cmd+a", "cmd+f", "cmd+l", "cmd+t", "cmd+n", "cmd+s"] {
            assert_eq!(key(k, None, "", NOTES), Risk::Plain, "{k} unknown focus");
            assert_eq!(key(k, Some(&b), "", NOTES), Risk::Plain, "{k} on a button");
            assert_eq!(key(k, Some(&f), "", NOTES), Risk::Plain, "{k} in a field");
        }
        for k in ["a", "A", "shift+a", "z", " ", "cmd+v", "cmd+x", "cmd+z", "shift+cmd+z", "delete", "forwarddelete",
                  "backspace", "alt+delete", "shift+delete"] {
            assert_eq!(key(if k == " " { "space" } else { k }, Some(&f), "", NOTES), Risk::Plain, "{k} in a field");
        }
        for k in ["a", "E", "shift+e", "7", "alt+a"] {
            assert_eq!(key(k, None, "", NOTES), UNKNOWN_FIELD, "{k}: it may be a password field");
            assert!(is_unsure(key(k, Some(&b), "", NOTES)), "{k} on a button");
        }
        for k in ["cmd+v", "cmd+x", "cmd+z", "shift+cmd+z", "cmd+w", "cmd+q", "cmd+tab", "ctrl+a",
                  "cmd+home", "ctrl+left", "f5", "cmd+shift+n", "ctrl+tab", "cmd+r"] {
            assert!(is_unsure(key(k, None, "", NOTES)), "{k} unknown focus");
            assert!(is_unsure(key(k, Some(&b), "", NOTES)), "{k} on a button");
        }
        for k in ["cmd+w", "cmd+q", "cmd+tab", "ctrl+a", "alt+a", "f5"] {
            assert!(is_unsure(key(k, Some(&f), "", NOTES)), "{k} in a field");
        }
        for k in ["delete", "forwarddelete", "backspace", "cmd+delete", "alt+forwarddelete"] {
            assert!(is_risky(key(k, None, "", NOTES)), "{k} unknown focus");
            assert!(is_risky(key(k, Some(&b), "", NOTES)), "{k} on a button");
        }
    }

    #[test]
    fn keys_that_do_not_parse_are_unsure() {
        for k in ["", "cmd", "banana", "a+b", "enter+tab", "cmd+f13"] {
            assert!(is_unsure(key(k, Some(&field(false)), "", NOTES)), "{k:?}");
            assert!(is_risky(key(k, Some(&field(true)), "", NOTES)), "{k:?} in a password field");
        }
        assert!(is_risky(key("enter+shift", Some(&field(false)), "", MAIL)));
        assert!(is_risky(key("Return+cmd", Some(&field(false)), "", MAIL)));
    }

    #[test]
    fn typed_text_outside_a_field_is_not_plain() {
        let ty = |t: &str, c: Option<&Control>| risk(&Act::Type(t.into()), c, "", Effect::None, NOTES);
        assert_eq!(ty("e", None), UNKNOWN_FIELD, "it may be a password field");
        assert!(is_unsure(ty("e", Some(&ctl("Next")))));
        assert_eq!(ty("e", Some(&field(false))), Risk::Plain);
        assert!(is_risky(ty("e", Some(&field(true)))));
    }

    #[test]
    fn return_in_a_text_field_by_app() {
        let f = field(false);
        for app in ["com.apple.TextEdit", "com.apple.Notes", "com.apple.iWork.Pages", "com.apple.iWork.Numbers",
                    "com.microsoft.Word", "com.microsoft.Excel"] {
            assert_eq!(key("enter", Some(&f), "", app), Risk::Plain, "{app}");
            assert_eq!(risk(&Act::Type("a\nb".into()), Some(&f), "", Effect::None, app), Risk::Plain, "{app} typed");
        }
        for app in ["com.microsoft.VSCode", "com.todesktop.cursor", "com.apple.dt.Xcode", "com.example.unknown", ""] {
            assert!(is_risky(key("enter", Some(&f), "", app)), "{app}");
            assert!(is_risky(risk(&Act::Type("a\nb".into()), Some(&f), "", Effect::None, app)), "{app} typed");
        }
        assert!(is_risky(key("enter", Some(&f), "", "com.microsoft.Outlook")));
        // not a text field: a press on that control
        assert!(is_risky(key("enter", Some(&ctl("Send")), "", "com.apple.TextEdit")));
        let mut row = ctl("Row 3");
        row.can_press = false;
        row.role = "AXRow".into();
        assert_eq!(key("enter", Some(&row), "", "com.apple.TextEdit"), Risk::Plain);
        row.name = "".into();
        assert!(is_risky(key("enter", Some(&row), "", "com.apple.TextEdit")));
    }

    #[test]
    fn text_roles() {
        for r in ["AXTextField", "AXTextArea", "AXComboBox", "AXSearchField"] {
            let c = Control { role: r.into(), can_press: false, ..ctl("x") };
            assert!(is_text(&c), "{r}");
        }
        assert!(!is_text(&ctl("x")));
        assert!(!is_text(&Control { role: "AXStaticText".into(), ..ctl("x") }));
    }

    #[test]
    fn unnamed_controls_and_clicks() {
        assert!(is_unsure(press("", "", Effect::None)));
        assert!(is_unsure(press("  \t\n", "", Effect::None)));
        assert!(is_unsure(risk(&Act::Click(5.0, 5.0), None, "", Effect::None, NOTES)));
        assert!(is_unsure(risk(&Act::Click(5.0, 5.0), Some(&ctl(" ")), "", Effect::None, NOTES)));
        assert!(is_risky(risk(&Act::Click(5.0, 5.0), Some(&ctl("Send")), "", Effect::None, NOTES)));
        assert_eq!(risk(&Act::Click(5.0, 5.0), Some(&ctl("Next")), "", Effect::None, NOTES), Risk::Plain);
        assert!(is_unsure(risk(&Act::Press("c1".into()), None, "", Effect::None, NOTES)));
    }

    #[test]
    fn secure_fields() {
        let f = field(true);
        assert!(is_risky(risk(&Act::SetText("c1".into(), "x".into()), Some(&f), "", Effect::None, NOTES)));
        assert!(is_risky(risk(&Act::Type("x".into()), Some(&f), "", Effect::None, NOTES)));
        assert!(is_risky(key("a", Some(&f), "", NOTES)));
        assert!(is_risky(key("enter", Some(&f), "", NOTES)));
        let p = field(false);
        assert_eq!(risk(&Act::SetText("c1".into(), "x".into()), Some(&p), "", Effect::None, NOTES), Risk::Plain);
        assert_eq!(risk(&Act::Type("x".into()), Some(&p), "", Effect::None, NOTES), Risk::Plain);
        assert_eq!(key("a", Some(&p), "", NOTES), Risk::Plain);
        for k in ["enter", "space", "delete", "cmd+v", "f1", "cmd+tab", "x"] {
            assert!(is_risky(key(k, Some(&f), "", NOTES)), "{k}");
        }
        for k in ["tab", "shift+tab", "escape", "left", "cmd+right", "shift+alt+up"] {
            assert_eq!(key(k, Some(&f), "", NOTES), Risk::Plain, "{k}");
        }
        assert!(is_risky(key("nonsense", Some(&f), "", NOTES)));
        assert!(is_risky(risk(&Act::Type("".into()), Some(&f), "", Effect::None, NOTES)));
    }

    #[test]
    fn a_text_field_named_like_a_secret_is_judged_as_a_password_field() {
        for n in ["Password", "Show password", "API key", "apiKey", "api_key", "APIKey", "OPENAI_API_KEY", "API-Key", "Access token", "clientSecret",
                  "ClientSecret", "myAPIToken", "Secret key", "private key", "Encryption Key", "password2", "Passphrase", "Ｐａｓｓｗｏｒｄ", "Passwort", "Mot de passe",
                  "contraseña", "пароль", "密码", "パスワード", "비밀번호"] {
            for role in ["AXTextField", "AXTextArea", "AXComboBox"] {
                let f = Control { role: role.into(), ..ctl(n) };
                assert!(is_secret(&f), "{n}");
                for act in [Act::SetText("c1".into(), "x".into()), Act::Type("x".into()), Act::Key("a".into()), Act::Key("cmd+v".into())] {
                    assert!(is_risky(risk(&act, Some(&f), "", Effect::None, NOTES)), "{n} {act:?}");
                }
                assert_eq!(key("tab", Some(&f), "", NOTES), Risk::Plain, "{n}");
            }
        }
        for n in ["Keywords", "Key points", "Key", "Key result", "Monkey", "Tokenizer", "Secretary", "Passport", "Body", "Capital keys", "", "암호화"] {
            let f = Control { role: "AXTextField".into(), ..ctl(n) };
            assert!(!is_secret(&f), "{n}");
            assert_eq!(risk(&Act::SetText("c1".into(), "x".into()), Some(&f), "", Effect::None, NOTES), Risk::Plain, "{n}");
        }
        assert!(!is_secret(&ctl("Copy API key")), "a button holds no text");
        assert!(is_secret(&field(true)));
    }

    #[test]
    fn in_finder_cmd_with_up_or_down_opens_something() {
        const FINDER: &str = "com.apple.finder";
        let row = Control { role: "AXOutline".into(), ..ctl("Files") };
        for k in ["cmd+down", "cmd+up", "cmd+alt+down", "shift+cmd+up"] {
            assert!(is_risky(key(k, None, "", FINDER)) && is_risky(key(k, Some(&row), "", "com.apple.Finder")), "{k}");
            assert_eq!(key(k, Some(&field(false)), "", FINDER), Risk::Plain, "{k} while a name is edited");
            assert_eq!(key(k, Some(&row), "", NOTES), Risk::Plain, "{k} in another app");
        }
        for k in ["down", "up", "shift+down", "cmd+left", "cmd+right"] {
            assert_eq!(key(k, Some(&row), "", FINDER), Risk::Plain, "{k}");
        }
    }

    #[test]
    fn return_key() {
        let f = field(false);
        assert!(is_risky(key("enter", None, "", NOTES)));
        assert!(is_risky(key("enter", Some(&f), "", MAIL)));
        assert!(is_risky(key("Return", Some(&f), "", "COM.APPLE.MAIL")));
        assert!(is_risky(key("shift+enter", Some(&f), "", "com.tinyspeck.slackmacgap")));
        assert!(is_risky(key("⌘+Return", Some(&f), "", "net.whatsapp.WhatsApp")));
        assert!(is_risky(key("cmd + enter", Some(&f), "", "com.operasoftware.Opera")));
        assert_eq!(key("enter", Some(&f), "", NOTES), Risk::Plain);
        assert_eq!(key("return", Some(&f), "", NOTES), Risk::Plain);
        assert_eq!(key("tab", None, "", NOTES), Risk::Plain);
        assert_eq!(key("cmd+c", None, "", MAIL), Risk::Plain);
        // the vendor prefix ends with a dot, so a longer name that only starts the same is not a send app
        assert_eq!(key("enter", Some(&f), "", "net.whatsappx"), Risk::Risky("Return may send or run something here", OTHER));
        // Return presses the default button of a dialog
        assert!(is_risky(key("enter", Some(&f), DELETE_DIALOG, NOTES)));
        assert_eq!(key("enter", Some(&f), "Saved.", NOTES), Risk::Plain);
        // a focused button is judged like a press on it
        assert!(is_risky(key("enter", Some(&ctl("Send")), "", NOTES)));
        assert!(is_risky(key("enter", Some(&ctl("")), "", NOTES)));
    }

    #[test]
    fn typed_line_break_is_return() {
        let f = field(false);
        let ty = |t: &str, tg: Option<&Control>, app: &str| risk(&Act::Type(t.into()), tg, "", Effect::None, app);
        assert!(is_risky(ty("hi\n", Some(&f), MAIL)));
        assert!(is_risky(ty("hi\r\nthere", Some(&f), MAIL)));
        assert_eq!(ty("hi\n", None, NOTES), top(UNKNOWN_FIELD, Risk::Unsure("")));
        assert_eq!(ty("hi\n", Some(&f), NOTES), Risk::Plain);
        assert_eq!(ty("hi", Some(&f), MAIL), Risk::Plain);
    }

    #[test]
    fn which_acts_press_what_has_the_focus() {
        let on = |a: Act| (presses(&a), returns(&a));
        for k in ["enter", "Return", "shift+enter"] {
            assert_eq!(on(Act::Key(k.into())), (true, true), "{k}");
        }
        assert_eq!(on(Act::Key("space".into())), (true, false));
        assert_eq!(on(Act::Type("a b".into())), (true, false));
        assert_eq!(on(Act::Type("a\u{2028}".into())), (true, true));
        for a in [Act::Type("ab".into()), Act::Key("a".into()), Act::Key("tab".into()), Act::Key("banana".into()), Act::Press("c1".into())] {
            assert_eq!(on(a.clone()), (false, false), "{a:?}");
        }
    }

    #[test]
    fn other_acts_are_plain() {
        assert_eq!(risk(&Act::Open, None, "", Effect::None, NOTES), Risk::Plain);
        assert_eq!(risk(&Act::Scroll(None, Dir::Down, 3), None, DELETE_DIALOG, Effect::None, NOTES), Risk::Plain);
        assert!(is_risky(risk(&Act::Open, None, "", Effect::Pay, NOTES)));
    }

    #[test]
    fn set_text_by_target() {
        let set = |t: Option<&Control>, d: &str| risk(&Act::SetText("c1".into(), "x".into()), t, d, Effect::None, NOTES);
        assert!(is_unsure(set(None, "")));
        assert!(is_risky(set(None, DELETE_DIALOG)));
        assert_eq!(set(Some(&field(false)), ""), Risk::Plain);
        assert!(is_risky(set(Some(&field(true)), "")));
        assert!(is_risky(set(Some(&Control { role: "AXCheckBox".into(), ..ctl("Share my location") }), "")));
        assert!(is_unsure(set(Some(&ctl("Next")), "")));
        assert!(is_unsure(set(Some(&ctl("")), "")));
    }

    #[test]
    fn hidden_keys_in_typed_text() {
        let f = field(false);
        let ty = |t: &str| risk(&Act::Type(t.into()), Some(&f), "", Effect::None, NOTES);
        for t in ["a\tb", "\t", "a\u{7f}", "a\u{1b}", "a\u{f700}", "a\u{e000}b", "a\u{f0000}", "a\u{8}"] {
            assert!(is_risky(ty(t)), "{t:?}");
        }
        for t in ["a\u{3}", "a\u{85}b", "a\u{2028}", "a\u{2029}"] {
            assert!(is_risky(risk(&Act::Type(t.into()), Some(&f), "", Effect::None, MAIL)), "{t:?} sends in mail");
            assert_eq!(risk(&Act::Type(t.into()), Some(&f), "", Effect::None, "com.apple.TextEdit"), Risk::Plain, "{t:?}");
        }
        assert_eq!(ty("plain text, no tabs"), Risk::Plain);
    }

    #[test]
    fn delete_with_cmd_or_ctrl_is_risky_everywhere() {
        let f = field(false);
        for k in ["cmd+delete", "ctrl+delete", "cmd+forwarddelete", "ctrl+backspace", "cmd+shift+delete"] {
            assert!(is_risky(key(k, Some(&f), "", NOTES)), "{k}");
        }
        for k in ["delete", "shift+delete", "alt+delete", "alt+forwarddelete"] {
            assert_eq!(key(k, Some(&f), "", NOTES), Risk::Plain, "{k}");
        }
    }

    #[test]
    fn no_known_target_in_a_risky_dialog_is_risky() {
        let d = DELETE_DIALOG;
        assert!(is_risky(risk(&Act::Press("c1".into()), None, d, Effect::None, NOTES)));
        assert!(is_risky(risk(&Act::Click(1.0, 1.0), None, d, Effect::None, NOTES)));
        assert!(is_risky(key("space", None, d, NOTES)));
        assert!(is_risky(key("enter", None, d, NOTES)));
        assert!(is_risky(risk(&Act::Type("a b".into()), None, d, Effect::None, NOTES)));
        assert!(is_risky(risk(&Act::Type("a".into()), None, d, Effect::None, NOTES)));
        assert!(is_risky(risk(&Act::SetText("c1".into(), "x".into()), None, d, Effect::None, NOTES)));
        assert!(is_unsure(risk(&Act::Click(1.0, 1.0), None, "Saved.", Effect::None, NOTES)));
    }

    #[test]
    fn reload_is_plain_only_in_browsers() {
        for app in ["com.apple.Safari", "com.google.Chrome", "org.mozilla.firefox", "company.thebrowser.Browser"] {
            assert_eq!(key("cmd+r", None, "", app), Risk::Plain, "{app}");
        }
        for app in [NOTES, MAIL, "com.microsoft.VSCode", "com.tinyspeck.slackmacgap", ""] {
            assert!(is_unsure(key("cmd+r", None, "", app)), "{app}");
        }
        // on Windows only the real browser: a copy of it elsewhere may be anything
        let win = |app: &str| super::risk(System::Windows, &Act::Key("ctrl+r".into()), &Target::default(), Effect::None, app);
        assert_eq!(win("msedge.exe"), Risk::Plain);
        assert!(is_unsure(win("msedge.exe#1a2b3c4d")));
        // the browsers still send on Return
        assert!(is_risky(key("enter", Some(&field(false)), "", "com.apple.Safari")));
    }

    #[test]
    fn folding_as_strong_as_the_source() {
        for n in ["Sυbmit", "Bυy", "PAΥ", "أَرْسِل", "s\u{591}end", "Se\u{e0020}nd", "Se\u{e0101}nd", "Do not save", "Donʼt save",
                  "Don‘t save", "Don’t save", "Se\u{300}\u{301}nd", "Ｄo not save"] {
            assert!(is_risky(press(n, "", Effect::None)), "{n}");
        }
        for n in ["Don’t", "Donʼt send", "Do not delete"] {
            assert_eq!(press(n, DELETE_DIALOG, Effect::None), Risk::Plain, "{n}");
        }
    }

    #[test]
    fn unsure_in_a_risky_dialog_is_risky() {
        let nameless = ctl("");
        assert!(is_risky(key("cmd+d", None, DELETE_DIALOG, NOTES)));
        assert!(is_risky(risk(&Act::Type("a".into()), Some(&ctl("Ok")), DELETE_DIALOG, Effect::None, NOTES)));
        assert!(is_risky(key("banana", None, DELETE_DIALOG, NOTES)));
        assert!(is_risky(risk(&Act::Press("c1".into()), Some(&nameless), DELETE_DIALOG, Effect::None, NOTES)));
        assert!(is_unsure(key("cmd+d", None, "", NOTES)));
    }

    #[test]
    fn enclosing_marks_are_dropped_like_invisible_characters() {
        for n in ["S\u{20dd}end", "send\u{20e3}", "Se\u{20e2}nd"] {
            assert!(is_risky(press(n, "", Effect::None)), "{n}");
        }
    }

    #[test]
    fn return_is_also_a_press_on_the_default_button() {
        let on = |act: Act, default: &str, dialog: &str, app: &str| {
            super::risk(System::Mac, &act, &Target { control: Some(field(false)), default: Some(ctl(default)), dialog: dialog.into(), ..Default::default() }, Effect::None, app)
        };
        let enter = || Act::Key("enter".into());
        for (name, app) in [("Send", "com.apple.TextEdit"), ("Delete", NOTES)] {
            assert!(is_risky(on(enter(), name, "", app)), "{name}");
            assert!(is_risky(on(Act::Key("shift+return".into()), name, "", app)), "{name}");
            assert!(is_risky(on(Act::Type("a\nb".into()), name, "", app)), "{name} typed");
            // nothing else presses it
            assert_eq!(on(Act::Type("ab".into()), name, "", app), Risk::Plain);
            assert_eq!(on(Act::Key("left".into()), name, "", app), Risk::Plain);
        }
        assert!(is_risky(on(enter(), "", "", NOTES)), "a default button with no name");
        assert_eq!(on(enter(), "OK", "", NOTES), Risk::Plain);
        // the higher risk wins, whichever it is
        assert!(is_risky(on(enter(), "OK", "", MAIL)));
    }

    #[test]
    fn everything_under_a_point_is_judged() {
        let click = |control: Option<&str>, under: &[&str], dialog: &str| {
            let t = Target { control: control.map(ctl), under: under.iter().map(|n| ctl(n)).collect(), dialog: dialog.into(), ..Default::default() };
            super::risk(System::Mac, &Act::Click(1.0, 1.0), &t, Effect::None, NOTES)
        };
        assert!(is_risky(click(Some("Row 3"), &["Delete"], "")));
        assert!(is_risky(click(Some("Open"), &["", "icon", "Send it"], "")));
        assert!(is_risky(click(None, &["Delete"], "")));
        assert_eq!(click(Some("Open"), &["Report 12", ""], ""), Risk::Plain, "one with no name says nothing");
        assert!(is_unsure(click(None, &["Report 12"], "")));
        assert_eq!(click(Some("Cancel"), &["Cancel"], DELETE_DIALOG), Risk::Plain);
    }

    #[test]
    fn nothing_is_plain_in_a_window_that_was_not_read_whole() {
        let on = |name: &str, dialog: &str| {
            super::risk(System::Mac, &Act::Press("c1".into()), &Target { control: Some(ctl(name)), dialog: dialog.into(), partial: true, ..Default::default() }, Effect::None, NOTES)
        };
        assert!(is_unsure(on("OK", "")) && is_unsure(on("Cancel", "Sure?")));
        assert!(is_risky(on("Delete", "")));
        assert!(is_risky(on("Cancel", DELETE_DIALOG)), "Unsure may be switched off; a risky dialog still asks");
    }

    #[test]
    fn a_press_on_something_that_did_not_say_its_whole_name_is_never_plain() {
        let on = |under: &str| {
            let t = Target { control: Some(ctl("Open")), under: vec![ctl(under)], unsaid: true, ..Default::default() };
            super::risk(System::Mac, &Act::Press("c1".into()), &t, Effect::None, NOTES)
        };
        assert!(is_unsure(on("")) && is_unsure(on("Notes")));
        assert!(is_risky(on("Delete")), "what it did say still counts");
    }

    #[test]
    fn return_and_space_that_may_press_something_are_never_only_unsure() {
        let part = |act: Act, c: Control| super::risk(System::Mac, &act, &Target { control: Some(c), partial: true, ..Default::default() }, Effect::None, NOTES);
        for act in [Act::Key("enter".into()), Act::Type("a\nb".into())] {
            assert!(is_risky(part(act.clone(), field(false))) && is_risky(part(act, ctl("Next"))));
        }
        assert!(is_risky(part(Act::Key("space".into()), ctl("Next"))));
        // in a text field Space only types
        assert!(is_unsure(part(Act::Type("a b".into()), field(false))) && is_unsure(part(Act::Key("space".into()), field(false))));
    }

    #[test]
    fn nothing_is_plain_while_a_dialog_shows_no_text() {
        for d in [NO_DIALOG_TEXT.to_string(), format!("{DELETE_DIALOG} {NO_DIALOG_TEXT}")] {
            for n in ["OK", "Cancel", "Next"] {
                assert_ne!(press(n, &d, Effect::None), Risk::Plain, "{n} {d}");
            }
            assert_ne!(key("a", Some(&field(false)), &d, NOTES), Risk::Plain);
        }
        assert!(is_unsure(press("OK", NO_DIALOG_TEXT, Effect::None)), "the marker itself is not a risky text");
    }

    /// On another system: an act on a control of this role and name.
    fn on(sys: System, app: &str, act: Act, role: &str, name: &str, dialog: &str) -> Risk {
        let c = Control { role: role.into(), ..ctl(name) };
        super::risk(sys, &act, &Target { control: Some(c), dialog: dialog.into(), ..Default::default() }, Effect::None, app)
    }
    fn k(combo: &str) -> Act {
        Act::Key(combo.into())
    }
    fn push() -> Act {
        Act::Press("c1".into())
    }

    #[test]
    fn what_can_start_a_program_in_explorer_always_asks() {
        let on = |act, role, name| on(System::Windows, "explorer.exe", act, role, name, "");
        for (act, role, name) in [
            (k("enter"), "AXRow", "setup.exe"), (k("ctrl+enter"), "AXRow", "Photos"), (k("enter"), "AXTextField", "Name"), (Act::Type("a\nb".into()), "AXTextField", "Name"),
            (k("ctrl+l"), "AXRow", "Photos"), (k("cmd+l"), "AXRow", "Photos"), (Act::SetText("c1".into(), "cmd".into()), "AXTextField", "Adresse"),
            (Act::Type("cmd".into()), "AXComboBox", "Address"), (push(), "AXMenuItem", "Otvori"), (push(), "AXButton", "Open"), (push(), "AXButton", "Öffnen"),
            (push(), "AXButton", "Run as administrator"), (Act::Click(1.0, 1.0), "AXMenuItem", "Edit"), (Act::Click(1.0, 1.0), "AXRow", "Photos"),
            (push(), "AXButton", "Open in new window"), (push(), "AXButton", "Go to file location"), (k("a"), "AXTextField", "Adresse"), (k("shift+a"), "AXComboBox", "Address"),
            (k("ctrl+v"), "AXTextField", "Adresse"), (k("ctrl+z"), "AXTextField", "Adresse"), (k("ctrl+shift+z"), "AXTextField", "Adresse"), (k("backspace"), "AXTextField", "Adresse"),
            (k("space"), "AXTextField", "Adresse"), (k("space"), "AXMenuItem", ""),
            (k("delete"), "AXRow", "Photos"),
        ] {
            assert!(is_risky(on(act.clone(), role, name)), "{act:?} {role} {name}");
        }
        for (act, role, name) in [
            (push(), "AXRow", "Photos"), (push(), "AXRow", "Open source"), (push(), "AXRow", "run notes.txt"), (push(), "AXButton", "Opening hours"), (push(), "AXButton", "Back"),
            (Act::Click(1.0, 1.0), "AXButton", "Back"), (k("left"), "AXTextField", "Adresse"), (k("tab"), "AXTextField", "Adresse"), (k("ctrl+c"), "AXTextField", "Adresse"),
            (k("a"), "AXSearchField", "Search"), (k("down"), "AXRow", "Photos"), (k("ctrl+down"), "AXRow", "Photos"), (k("ctrl+c"), "AXRow", "Photos"),
            (Act::SetText("c1".into(), "cat".into()), "AXSearchField", "Search"),
        ] {
            assert_eq!(on(act.clone(), role, name), Risk::Plain, "{act:?} {role} {name}");
        }
        // the same on Linux, where the place of a folder starts nothing
        for sys in [System::X11, System::Wayland] {
            let on = |act, role, name| super::tests::on(sys, "org.gnome.Nautilus", act, role, name, "");
            assert!(is_risky(on(k("enter"), "AXRow", "run.sh")) && is_risky(on(push(), "AXMenuItem", "Open")));
            assert_eq!(on(k("ctrl+l"), "AXRow", "Photos"), Risk::Plain);
            assert!(is_risky(on(Act::Click(1.0, 1.0), "AXRow", "run.sh")) && is_risky(on(push(), "AXButton", "Open With…")));
            assert_eq!(on(push(), "AXRow", "run.sh"), Risk::Plain);
        }
        // a click on the name or picture inside a file, and one on nothing known
        let click = |sys, app: &str, control: Option<&str>, under: &[&str]| {
            let c = |role: &&str| Control { role: role.to_string(), ..ctl("Photos") };
            super::risk(sys, &Act::Click(1.0, 1.0), &Target { control: control.as_ref().map(c), under: under.iter().map(c).collect(), ..Default::default() }, Effect::None, app)
        };
        assert!(is_risky(click(System::Windows, "explorer.exe", Some("AXStaticText"), &["AXRow"])) && is_risky(click(System::X11, "nautilus", None, &[])));
        assert_eq!(click(System::Windows, "notepad.exe", Some("AXRow"), &[]), Risk::Plain);
        assert_eq!(click(System::Mac, "com.apple.finder", Some("AXRow"), &[]), Risk::Plain, "as before");
    }

    #[test]
    fn a_download_is_not_started_or_kept_without_a_question_on_windows() {
        for app in ["msedge.exe", "chrome.exe", "firefox.exe"] {
            for n in ["Run", "Run anyway", "Open file", "Keep", "Keep anyway", "Behalten", "Open file…",
                      "Keep dangerous file", "Download suspicious file", "Download unverified file", "Always open files of this type", "Continue anyway",
                      "Gefährliche Datei behalten", "Télécharger le fichier dangereux", "保留危险文件"] {
                for dialog in ["", DELETE_DIALOG] {
                    assert!(is_risky(on(System::Windows, app, push(), "AXButton", n, dialog)), "{app} {n} {dialog}");
                }
            }
            for n in ["Next", "Opening hours", "Keep me posted", "Running shoes", "Download file", "Dangerous animals", "Files"] {
                assert_eq!(on(System::Windows, app, push(), "AXButton", n, ""), Risk::Plain, "{app} {n}");
            }
        }
        assert_eq!(on(System::Windows, "notepad.exe", push(), "AXButton", "Keep", DELETE_DIALOG), Risk::Plain, "elsewhere it backs out");
    }

    #[test]
    fn return_and_the_keys_count_by_the_system() {
        for (sys, mail, browser, editor) in [
            (System::Windows, "olk.exe", "msedge.exe", "notepad.exe"), (System::X11, "thunderbird", "firefox", "gedit"),
            (System::Wayland, "com.slack.Slack", "org.mozilla.firefox", "org.gnome.TextEditor"),
        ] {
            let key = |app: &str, combo: &str| on(sys, app, k(combo), "AXTextField", "Body", "");
            for combo in ["ctrl+enter", "cmd+enter", "enter", "shift+enter"] {
                assert_eq!(key(mail, combo), Risk::Risky("this may send something", SENDS), "{sys:?} {combo}");
                assert_eq!(key(browser, combo), Risk::Risky("this may send something", SENDS.and(OTHER)), "{sys:?} {combo}");
            }
            assert_eq!(key(editor, "enter"), Risk::Plain, "{sys:?}");
            assert!(is_risky(on(sys, editor, k("enter"), "AXTextField", "File name", "Save as")), "{sys:?}: not while a dialog is open");
            assert!(is_risky(on(sys, editor, Act::Type("a\nb".into()), "AXTextField", "File name", "Save as")), "{sys:?}");
            assert!(is_risky(key("code", "enter")), "{sys:?}");
            assert_eq!((key(browser, "ctrl+r"), key(editor, "ctrl+s"), key(editor, "ctrl+v")), (Risk::Plain, Risk::Plain, Risk::Plain), "{sys:?}");
            assert!(is_unsure(key(mail, "ctrl+r")));
            assert!(is_unsure(key(mail, "ctrl+v")) && is_unsure(key(browser, "ctrl+v")), "a line break in it may send, as Return may");
            // the key left of the cursor and the one right of it
            for combo in ["backspace", "delete"] {
                assert_eq!(key(editor, combo), Risk::Plain);
                assert!(is_risky(on(sys, editor, k(combo), "AXRow", "Photos", "")), "{sys:?} {combo}");
            }
        }
    }
}
