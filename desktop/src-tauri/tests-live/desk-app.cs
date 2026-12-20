// The app the live tests of desk/win build (with the csc.exe of Windows, so C# 5), look at and act in. It prints one line
// for each thing that happens to it and never puts itself in front. Started with "front x y width height" it is the app the
// user works in: one text area, in front, over that place. Started with "hang" it answers nobody from the fifth second on, with
// "unaware" it does not know that a screen can be scaled.
using System;
using System.Drawing;
using System.Windows.Forms;

class DeskApp : Form
{
    readonly bool front;
    int presses;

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
        var count = Add(new Button { Text = "Count" }, "Count", 20, 20, 120, 30);
        count.Click += delegate { Say("pressed name=Count " + ++presses); };
        Add(new Button { Text = "Nothing" }, "Nothing", 150, 20, 120, 30);
        var box = Add(new Button { Text = "Message" }, "Message", 280, 20, 120, 30);
        box.Click += delegate { Say("pressed name=Message"); MessageBox.Show(this, "Delete Report 12?", "Sure"); Say("message closed"); };
        var ready = Add(new CheckBox { Text = "Ready" }, "Ready", 420, 20, 120, 30);
        ready.CheckedChanged += delegate { Say("checked " + ready.Checked); };
        var name = Add(new TextBox(), "Report name", 20, 70, 250, 24);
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
        Add(new Panel { BackColor = Color.FromArgb(255, 0, 255) }, "Pad", 20, 330, 520, 100);
    }

    [System.Runtime.InteropServices.DllImport("user32.dll")] static extern bool SetProcessDPIAware();

    [STAThread]
    static void Main(string[] a)
    {
        if (Array.IndexOf(a, "unaware") < 0) SetProcessDPIAware();
        Application.EnableVisualStyles();
        Application.Run(new DeskApp(a));
    }
}
