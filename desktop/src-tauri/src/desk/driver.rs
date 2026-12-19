// The plain types an app driver and the gate share.

#[derive(Clone, Debug, PartialEq)]
pub struct AppId {
    pub name: String,
    pub id: String,
    pub pid: i32,
    pub started: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Control {
    pub id: String,
    pub role: String,
    pub name: String,
    pub secure: bool,
    pub can_press: bool,
    pub frame: [f64; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Press(String),
    SetText(String, String),
    Click(f64, f64),
    Type(String),
    Key(String),
    Scroll(Option<String>, Dir, u8),
    Open,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Dir {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Effect {
    None,
    Send,
    Delete,
    Pay,
    Secret,
}
