use super::*;

const NOTES: &str = "com.apple.notes";

fn ctl(name: &str) -> Control {
    Control { id: "c1".into(), role: "AXButton".into(), name: name.into(), secure: false, can_press: true, frame: [0.0; 4] }
}
fn field(name: &str) -> Control {
    Control { role: "AXTextField".into(), can_press: false, ..ctl(name) }
}
fn on(t: Target, effect: Effect) -> Risk {
    risk(System::Mac, &Act::Press("c1".into()), &t, effect, NOTES)
}
fn press(name: &str) -> Risk {
    on(Target { control: Some(ctl(name)), ..Default::default() }, Effect::None)
}

// every word that asked before the words were split by what they do
#[test]
fn no_word_asks_less_than_before() {
    let words = include_str!("before.txt");
    assert!(words.lines().count() > 500);
    for w in words.lines() {
        assert!(matches!(press(w), Risk::Risky(..)), "{w}");
    }
}

fn of(r: Risk) -> Vec<Kind> {
    let Risk::Risky(_, k) = r else { panic!("{r:?}") };
    [Kind::Send, Kind::Delete, Kind::Pay, Kind::Secret, Kind::Other].into_iter().filter(|x| k.and(Kinds::of(*x)) == k).collect()
}
fn says(name: &str, dialog: &str, effect: Effect) -> Vec<Kind> {
    of(on(Target { control: Some(ctl(name)), dialog: dialog.into(), ..Default::default() }, effect))
}

#[test]
fn each_language_has_words_for_each_kind() {
    use Kind::*;
    for (kind, names) in [
        (Send, ["Send", "Enviar", "Envoyer", "Senden", "Envie", "Отправить", "إرسال", "भेजें", "发送", "發送", "送信", "보내기"]),
        (Delete, ["Delete", "Eliminar", "Supprimer", "Löschen", "Excluir", "Удалить", "حذف", "हटाएं", "删除", "刪除", "削除", "삭제"]),
        (Pay, ["Buy now", "Pagar", "Payer", "Bezahlen", "Finalizar compra", "Оплатить", "ادفع", "भुगतान करें", "支付", "購買", "購入", "결제"]),
        (Secret, ["Password", "Contraseña", "Mot de passe", "Kennwort", "Senha", "Пароль", "كلمة المرور", "पासवर्ड", "密码", "密碼", "パスワード", "비밀번호"]),
        (Other, ["Sign in", "Iniciar sesión", "Se connecter", "Anmelden", "Cancelar inscrição", "Войти", "تسجيل الدخول", "लॉगिन", "登录", "取消訂閱", "ログイン", "로그인"]),
    ] {
        for n in names {
            assert_eq!(of(press(n)), [kind], "{n}");
        }
    }
}

#[test]
fn what_the_user_can_not_tick_is_other() {
    for n in ["Confirm", "Approve", "Merge pull request", "Install", "Sign in", "Subscribe", "Share", "Deploy", "Allow", "Accept",
              "Reset", "Discard", "Don't save", "Transfer ownership", "Unsubscribe", "Cancel subscription", "Uninstall", "Format"] {
        assert_eq!(of(press(n)), [Kind::Other], "{n}");
    }
    // "subscribe" in Arabic begins like "buy"
    for n in ["اشترك", "الاشتراك"] {
        assert!(of(press(n)).contains(&Kind::Other), "{n}");
    }
}

#[test]
fn a_name_has_every_kind_of_its_words() {
    use Kind::*;
    for (n, want) in [
        ("Delete and send", vec![Send, Delete]),
        ("Send and share", vec![Send, Other]),
        ("Pay, then delete the password", vec![Delete, Pay, Secret]),
        ("Send €50", vec![Send, Pay]),
        ("Send money", vec![Send, Pay]),
        ("Send API token", vec![Send, Secret]),
    ] {
        assert_eq!(of(press(n)), want, "{n}");
    }
    // money alone asks nothing new
    assert_eq!(press("€50"), Risk::Plain);
    assert_eq!(press("Copy token"), Risk::Plain);
}

#[test]
fn a_disguised_word_has_the_kind_of_the_word() {
    for n in ["Ѕеnd", "sénd", "Ｓｅｎｄ", "s\u{200b}end", "Send™", "send_button", "Ⓢend"] {
        assert_eq!(of(press(n)), [Kind::Send], "{n}");
    }
    for n in ["Dеlеtе", "delété", "Delete①"] {
        assert_eq!(of(press(n)), [Kind::Delete], "{n}");
    }
}

#[test]
fn a_dialog_and_the_agent_add_kinds_and_take_none_away() {
    use Kind::*;
    assert_eq!(says("Send", "Enter your password to go on", Effect::None), [Send, Secret]);
    assert_eq!(says("OK", "Delete Report 12?", Effect::None), [Delete]);
    assert_eq!(says("Send", "", Effect::Delete), [Send, Delete]);
    assert_eq!(says("Share", "", Effect::Send), [Send, Other]);
    assert_eq!(says("Next", "", Effect::Pay), [Pay]);
    assert_eq!(says("Next", "", Effect::Secret), [Secret]);
}

#[test]
fn what_else_the_act_hits_adds_its_kinds() {
    let t = Target { control: Some(ctl("Send")), under: vec![ctl("Delete all")], ..Default::default() };
    assert_eq!(of(on(t, Effect::None)), [Kind::Send, Kind::Delete]);
    let t = Target { control: Some(field("Message")), default: Some(ctl("Buy now")), ..Default::default() };
    let r = risk(System::Mac, &Act::Key("enter".into()), &t, Effect::None, "com.tinyspeck.slackmacgap");
    assert_eq!(of(r), [Kind::Send, Kind::Pay]);
}

// what is unsure is never ticked, so a known word beside it must not hide it
#[test]
fn a_known_word_does_not_hide_what_is_not_known() {
    let send = || Target { control: Some(ctl("Send")), ..Default::default() };
    for t in [Target { partial: true, ..send() }, Target { unsaid: true, ..send() }, Target { dialog: NO_DIALOG_TEXT.into(), ..send() },
              Target { under: vec![], control: Some(ctl("")), dialog: "Send this?".into(), ..send() }] {
        assert_eq!(of(on(t.clone(), Effect::None)), [Kind::Send, Kind::Other], "{t:?}");
    }
    assert_eq!(of(on(Target::default(), Effect::Send)), [Kind::Send, Kind::Other]);
}

#[test]
fn a_field_for_a_secret_and_one_nobody_knows_are_secret() {
    let write = |act: &Act, c: Option<Control>| of(risk(System::Mac, act, &Target { control: c, ..Default::default() }, Effect::None, NOTES));
    let typed = Act::Type("hello".into());
    assert_eq!(write(&typed, Some(Control { secure: true, ..field("Field") })), [Kind::Secret]);
    assert_eq!(write(&Act::SetText("c1".into(), "x".into()), Some(field("API key"))), [Kind::Secret]);
    assert_eq!(write(&typed, None), [Kind::Secret]);
}

#[test]
fn return_is_a_send_only_where_it_is_known_to_send() {
    let enter = |c: Option<Control>, app: &str| {
        of(risk(System::Mac, &Act::Key("enter".into()), &Target { control: c, ..Default::default() }, Effect::None, app))
    };
    const SLACK: &str = "com.tinyspeck.slackmacgap";
    assert_eq!(enter(Some(field("Message")), SLACK), [Kind::Send]);
    assert_eq!(enter(None, SLACK), [Kind::Send, Kind::Other]);
    assert_eq!(enter(Some(field("Message")), "com.google.chrome"), [Kind::Send, Kind::Other]);
    assert_eq!(enter(Some(field("Message")), "net.example.unknown"), [Kind::Other]);
}

#[test]
fn handing_in_a_form_may_be_more_than_sending() {
    for n in ["Submit", "Submit order", "Submitting", "Submission", "Soumettre", "Soumettez", "Einreichen", "सबमिट करें", "提交", "提出する", "제출"] {
        let k = of(press(n));
        assert!(k.contains(&Kind::Send) && k.contains(&Kind::Other), "{n}: {k:?}");
    }
}

#[test]
fn an_amount_of_money_is_a_number_beside_any_currency() {
    for n in ["Donate €50", "Book for €120", "Pay 50,- €", "50 CHF", "CHF 50", "500 kr", "500kr.", "0.1 BTC", "1 000,50 zł", "₿0.1", "R$ 20", "Rs. 300",
              "５０€", "50\u{a0}€", "5k $", "20 Kč", "300 руб", "100 ريال", "₹500", "500 रुपये", "5000円", "3万円", "100元", "5000원", "TRY 500", "3 TOP", "20 euros", "bid_50_usd"] {
        assert!(amount(n), "{n}");
    }
    for n in ["", "Send", "50", "€", "Select all 3 files", "Top 10", "Try 2 more", "Chapter 12", "Cup 4", "Mad 5", "Krone", "10:30", "Version 2.1", "Page 3 of 5", "80 %"] {
        assert!(!amount(n), "{n}");
    }
}

#[test]
fn for_a_job_an_amount_is_a_payment_wherever_the_act_meets_it() {
    use Kind::*;
    let go = |act: Act, t: &Target, wrote: bool, app: &str| with_amounts(risk(System::Mac, &act, t, Effect::None, app), &act, t, wrote);
    let button = |name: &str, dialog: &str| Target { control: Some(ctl(name)), dialog: dialog.into(), ..Default::default() };
    let press = |t: &Target| go(Act::Press("c1".into()), t, false, NOTES);
    assert_eq!(of(press(&button("Donate €50", ""))), [Pay]);
    assert_eq!(of(go(Act::Click(1.0, 1.0), &button("Donate €50", ""), false, NOTES)), [Pay]);
    assert_eq!(of(go(Act::Key("space".into()), &button("Donate €50", ""), false, NOTES)), [Pay]);
    assert_eq!(of(press(&button("OK", "Book the room for 120 CHF?"))), [Pay]);
    assert_eq!(of(press(&button("Send 500 kr", ""))), [Send, Pay]);
    assert_eq!(of(press(&Target { under: vec![ctl("€50")], ..button("Donate", "") })), [Pay]);
    // the way out of such a dialog stays open, and writing beside an amount pays nothing
    assert_eq!(press(&button("Cancel", "Book the room for 120 CHF?")), Risk::Plain);
    let body = Target { control: Some(field("At least €50")), ..Default::default() };
    assert_eq!(go(Act::Type("a b".into()), &body, false, NOTES), Risk::Plain);
    // what it sends: in this act, or written before
    const SLACK: &str = "com.tinyspeck.slackmacgap";
    let message = Target { control: Some(field("Message")), ..Default::default() };
    assert_eq!(of(go(Act::Type("here are 50 EUR\n".into()), &message, false, SLACK)), [Send, Pay]);
    assert_eq!(of(go(Act::Type("hello\n".into()), &message, false, SLACK)), [Send]);
    assert_eq!(of(go(Act::Press("c1".into()), &button("Send", ""), true, NOTES)), [Send, Pay]);
    assert_eq!(go(Act::Press("c1".into()), &button("Next", ""), true, NOTES), Risk::Plain);
    // a chat is asked as before
    assert_eq!(super::risk(System::Mac, &Act::Press("c1".into()), &button("Donate €50", ""), Effect::None, NOTES), Risk::Plain);
}
