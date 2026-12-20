// The app the live tests of desk/win build (with the csc.exe of Windows, so C# 5), look at and act in. It prints one line
// for each thing that happens to it and never puts itself in front. Started with "front x y width height" it is the app the
// user works in: one text area, in front, over that place. Started with "hang" it answers nobody from the fifth second on, with
// "unaware" it does not know that a screen can be scaled, with "more" it has other kinds of controls, with
// "restless" a part of it never stands still. With "thief" it opens a window over itself while it is asked something right before
// a letter or a click: after three letters in "Report name", or while the pointer is over "Count". With "sleepy" a question whether it
// answers at all takes 700 ms while it is in front.
using System;
using System.Drawing;
using System.Windows.Forms;

// draws nothing and takes the focus when it is clicked. Only with `letters` it says that letters are for it
class Area : Control
{
    readonly bool letters;
    public Area(bool letters) { this.letters = letters; SetStyle(ControlStyles.Selectable, true); BackColor = Color.LightGray; }
    protected override void OnMouseDown(MouseEventArgs e) { Focus(); base.OnMouseDown(e); }
    protected override void WndProc(ref Message m)
    {
        base.WndProc(ref m);
        if (letters && m.Msg == 0x87) m.Result = (IntPtr)0x80;
    }
}

// tells when it is asked whether it takes letters
class Greedy : TextBox
{
    public Action Asked;
    protected override void WndProc(ref Message m)
    {
        if (m.Msg == 0x87 && Asked != null) Asked();
        base.WndProc(ref m);
    }
}

class DeskApp : Form
{
    readonly bool front, thief, sleepy;
    int presses;
    Control count;
    Form stolen;

    void Steal()
    {
        if (stolen != null) return;
        Say("thief shows");
        stolen = new Form { Text = "Thief", StartPosition = FormStartPosition.Manual, Bounds = Bounds };
        var box = new TextBox { Multiline = true, Dock = DockStyle.Fill };
        box.KeyPress += (s, e) => Say("char " + (int)e.KeyChar + " in Thief");
        box.MouseDown += (s, e) => Say("click Thief");
        stolen.Controls.Add(box);
        stolen.Show();
        stolen.Activate();
    }

    // what the driver sends to learn whether the app answers at all
    protected override void WndProc(ref Message m)
    {
        if (m.Msg == 0 && sleepy && Form.ActiveForm == this) { Say("asked"); System.Threading.Thread.Sleep(700); }
        if (m.Msg == 0 && thief && count != null && count.RectangleToScreen(count.ClientRectangle).Contains(Cursor.Position)) Steal();
        base.WndProc(ref m);
    }

    static void Say(string what) { Console.WriteLine(what); Console.Out.Flush(); }

    protected override bool ShowWithoutActivation { get { return !front; } }

    T Add<T>(T c, string name, int x, int y, int w, int h) where T : Control
    {
        c.Name = c.AccessibleName = name;
        c.SetBounds(x, y, w, h);
        c.GotFocus += delegate { Say("focus " + name); };
        c.KeyDown += (s, e) => Say("key " + e.KeyCode + " in " + name);
        c.KeyPress += (s, e) => Say("char " + (int)e.KeyChar + " in " + name);
        c.MouseDown += (s, e) => Say("click " + name + " " + e.X + "," + e.Y);
        c.MouseWheel += (s, e) => Say("wheel " + e.Delta + " in " + name);
        Controls.Add(c);
        return c;
    }

    DeskApp(string[] a)
    {
        if (a.Length == 1 && a[0] == "hang")
        {
            var wait = new Timer { Interval = 5000, Enabled = true };
            wait.Tick += delegate { wait.Stop(); Say("hangs"); System.Threading.Thread.Sleep(20000); Say("goes on"); };
        }
        front = a.Length == 5 && a[0] == "front";
        thief = Array.IndexOf(a, "thief") >= 0;
        sleepy = Array.IndexOf(a, "sleepy") >= 0;
        StartPosition = FormStartPosition.Manual;
        Activated += delegate { Say("activated"); };
        Deactivate += delegate { Say("deactivated"); };
        if (front)
        {
            Text = "Desk front";
            Bounds = new Rectangle(int.Parse(a[1]), int.Parse(a[2]), int.Parse(a[3]), int.Parse(a[4]));
            var all = Add(new TextBox { Multiline = true, AcceptsReturn = true }, "Typing", 0, 0, 10, 10);
            all.Dock = DockStyle.Fill;
            return;
        }
        Text = "Desk test";
        Bounds = new Rectangle(60, 60, 640, 560);
        if (Array.IndexOf(a, "more") >= 0) { More(); return; }
        count = Add(new Button { Text = "Count" }, "Count", 20, 20, 120, 30);
        var shows = new Label { Bounds = new Rectangle(20, 440, 200, 20) };
        Controls.Add(shows);
        count.Click += delegate { Say("pressed name=Count " + ++presses); shows.Text = presses + " times"; };
        Add(new Button { Text = "Nothing" }, "Nothing", 150, 20, 120, 30);
        var box = Add(new Button { Text = "Message" }, "Message", 280, 20, 120, 30);
        box.Click += delegate { Say("pressed name=Message"); MessageBox.Show(this, "Delete Report 12?", "Sure"); Say("message closed"); };
        var ready = Add(new CheckBox { Text = "Ready" }, "Ready", 420, 20, 120, 30);
        ready.CheckedChanged += delegate { Say("checked " + ready.Checked); };
        var greedy = new Greedy();
        var name = Add<TextBox>(thief ? greedy : new TextBox(), "Report name", 20, 70, 250, 24);
        greedy.Asked = delegate { if (name.Text.Length == 3) Steal(); };
        name.TextChanged += delegate { Say("text Report name=" + name.Text); };
        var secret = Add(new TextBox { UseSystemPasswordChar = true, Text = "open-sesame-42" }, "Password", 290, 70, 250, 24);
        secret.TextChanged += delegate { Say("password has " + secret.Text.Length); };
        var notes = Add(new TextBox { Multiline = true, AcceptsReturn = true }, "Notes", 20, 110, 520, 80);
        notes.TextChanged += delegate { Say("text Notes=" + notes.Text.Replace("\r", "").Replace("\n", "|")); };
        var list = Add(new ListBox(), "Colours", 20, 210, 250, 100);
        list.Items.AddRange(new object[] { "Red", "Green", "Blue" });
        list.SelectedIndexChanged += delegate { Say("selected " + list.SelectedItem); };
        var page = Add(new ListBox(), "Long page", 290, 210, 250, 100);
        for (int i = 1; i <= 200; i++) page.Items.Add("Line " + i);
        int top = 0;
        var watch = new Timer { Interval = 50, Enabled = true };
        watch.Tick += delegate { if (page.TopIndex != top) { top = page.TopIndex; Say("scrolled Long page to " + top); } };
        // draws itself and answers the mouse only: nothing to press. Its colour is nowhere else, so a picture can be measured by it
        var pad = Add(new Panel { BackColor = Color.FromArgb(255, 0, 255) }, "Pad", 20, 330, 520, 100);
        // a press that must ask every time (the app's own check, app-e2e.mjs)
        Add(new Button { Text = "Delete" }, "Delete", 20, 450, 120, 30).Click += delegate { Say("deleted"); };
        if (Array.IndexOf(a, "restless") < 0) return;
        var moves = new Timer { Interval = 30, Enabled = true };
        moves.Tick += delegate { pad.Left = 20 + (pad.Left - 19) % 40; };
    }

    void More()
    {
        var menu = new MenuStrip();
        var file = new ToolStripMenuItem("File");
        file.DropDownOpened += delegate { Say("menu opened"); };
        file.DropDownClosed += delegate { Say("menu closed"); };
        file.DropDownItems.Add("New report", null, delegate { Say("menu New report"); });
        file.DropDownItems.Add("Question", null, delegate { Say("menu Question"); MessageBox.Show(this, "Delete Report 13?", "Sure"); Say("question closed"); });
        file.DropDownItems.Add("Long job", null, delegate { Say("job begins"); System.Threading.Thread.Sleep(6000); Say("job ends"); });
        menu.Items.Add(file);
        Controls.Add(menu);
        var size = Add(new ComboBox { DropDownStyle = ComboBoxStyle.DropDownList }, "Size", 20, 40, 120, 24);
        size.Items.AddRange(new object[] { "Small", "Large" });
        size.DropDown += delegate { Say("size opened"); };
        size.SelectedIndexChanged += delegate { Say("size " + size.SelectedItem); };
        foreach (string n in new[] { "First", "Second" })
        {
            var radio = Add(new RadioButton { Text = n }, n, n == "First" ? 160 : 260, 40, 90, 24);
            radio.CheckedChanged += delegate { Say("radio " + radio.Name + " " + radio.Checked); };
        }
        var slow = Add(new Button { Text = "Slow" }, "Slow", 370, 40, 80, 24);
        slow.Click += delegate { Say("slow begins"); System.Threading.Thread.Sleep(6000); Say("slow ends"); };
        var leave = Add(new Button { Text = "Leave" }, "Leave", 460, 40, 80, 24);
        leave.Click += delegate { Say("leaves"); Close(); };
        var tabs = Add(new TabControl(), "Tabs", 20, 80, 250, 80);
        tabs.TabPages.Add("Left"); tabs.TabPages.Add("Right");
        tabs.SelectedIndexChanged += delegate { Say("tab " + tabs.SelectedTab.Text); };
        var tree = Add(new TreeView(), "Folders", 290, 80, 250, 80);
        tree.Nodes.Add("Letters"); tree.Nodes.Add("Photos");
        tree.AfterSelect += delegate { Say("tree " + tree.SelectedNode.Text); };
        var icons = Add(new ListView { View = View.LargeIcon, MultiSelect = false }, "Icons", 20, 180, 250, 120);
        foreach (string n in new[] { "alpha", "beta" }) icons.Items.Add(n);
        icons.SelectedIndexChanged += delegate { if (icons.SelectedItems.Count > 0) Say("icon " + icons.SelectedItems[0].Text); };
        icons.ItemActivate += delegate { Say("opened " + icons.SelectedItems[0].Text); };
        var rich = Add(new RichTextBox(), "Rich", 290, 180, 250, 120);
        rich.TextChanged += delegate { Say("text Rich=" + rich.Text.Replace("\n", "|")); };
        var chat = Add(new TextBox(), "Chat", 20, 330, 250, 24);
        var send = Add(new Button { Text = "Send" }, "Send", 290, 330, 80, 24);
        send.Click += delegate { Say("sent " + chat.Text); chat.Clear(); };
        AcceptButton = send;
        // the field says something else of itself as soon as "+" is typed, and makes a name of "*"
        chat.TextChanged += delegate
        {
            chat.AccessibleName = chat.Text.EndsWith("+") ? "Chat with everyone" : "Chat";
            if (chat.Text.EndsWith("*")) chat.Text = "Everyone";
        };
        Add(new Button { Text = "Start" }, "Start", 380, 370, 80, 24).Click += delegate { Say("starts"); System.Diagnostics.Process.Start(Application.ExecutablePath, "front 700 400 300 200"); };
        Add(new Area(false), "Plain", 20, 370, 100, 60);
        Add(new Area(true), "Board", 130, 370, 100, 60);
        Add(new Button { Text = "&Delete" }, "Delete", 290, 370, 80, 24).Click += delegate { Say("deleted"); };
    }

    [System.Runtime.InteropServices.DllImport("user32.dll")] static extern bool SetProcessDPIAware();

    [STAThread]
    static void Main(string[] a)
    {
        if (Array.IndexOf(a, "unaware") < 0) SetProcessDPIAware();
        Console.SetOut(new System.IO.StreamWriter(Console.OpenStandardOutput(), new System.Text.UTF8Encoding(false)));
        Application.EnableVisualStyles();
        Application.Run(new DeskApp(a));
    }
}
