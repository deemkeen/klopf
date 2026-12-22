//! `klopf`: daemon, CLI and (from M5) MCP server in one binary.

use std::path::PathBuf;

mod autostart;
mod service;
mod setup;

use anyhow::Result;
use clap::{CommandFactory, FromArgMatches, Parser, Subcommand};
use klopf::{
    DEFAULT_PORT,
    client::{Client, ClientError},
    daemon::{Config, Daemon, Network, files},
    http::{
        api::{ChangeGrantBody, CreateGrantBody},
        files::{FetchBody, ListBody, RequestView},
        text,
    },
    store::{
        ALL, Agent, Contact, ContactState, Exception, ExceptionMode, Grant, GrantDirection, GrantState, LinkedVia,
        Lookup, find_in,
    },
};

#[derive(Parser)]
#[command(
    name = "klopf",
    version,
    about = "Let your agents work with other people's agents: messages, agents that start when a message arrives, \
             and shared folders with receipts."
)]
struct Cli {
    /// Data directory. Default: the platform's data directory for Klopf.
    #[arg(long, env = "KLOPF_DATA_DIR", global = true)]
    data_dir: Option<PathBuf>,

    /// Port of the local web UI and API.
    #[arg(long, env = "KLOPF_PORT", global = true, default_value_t = DEFAULT_PORT)]
    port: u16,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Set Klopf up on this computer: install the service, start the daemon, store your name
    /// and the computer's. Asks for the names on a terminal when the flags are left out.
    Setup {
        /// Your name, as others see it.
        #[arg(long)]
        name: Option<String>,
        /// The name of this computer, for example "Laptop".
        #[arg(long)]
        device: Option<String>,
        /// Print one JSON line instead of text. Asks nothing.
        #[arg(long)]
        json: bool,
    },
    /// The daemon as a service of your user: started when you log in, and again after a
    /// failure. A LaunchAgent on macOS, a systemd user unit on Linux.
    Service {
        #[command(subcommand)]
        command: ServiceCommand,
    },
    /// Start the daemon in the background and print the address of the web UI.
    Daemon {
        /// Run in this terminal instead, logging to it, until Ctrl-C. For launchd, systemd and
        /// debugging.
        #[arg(long)]
        foreground: bool,
        /// Set by `klopf daemon` for the process it starts: no lines meant for a terminal.
        #[arg(long, hide = true, requires = "foreground")]
        background: bool,
    },
    /// Stop the daemon that runs in the background.
    Stop,
    /// Print the end of the daemon's log, `klopf.log` in the data directory.
    Logs {
        /// How many lines.
        #[arg(short = 'n', long = "lines", default_value_t = 50)]
        lines: usize,
        /// Keep printing new lines as the daemon writes them, until Ctrl-C.
        #[arg(short = 'f', long)]
        follow: bool,
    },
    /// Open the web UI of your own Klopf on another computer, such as a server without a
    /// screen, in the browser here. The way there is your SSH; it stays open until Ctrl-C.
    Open {
        /// The computer as ssh takes it: a name from ~/.ssh/config, or <account>@<computer>.
        computer: String,
        /// The port Klopf uses there.
        #[arg(long, value_name = "PORT", default_value_t = DEFAULT_PORT)]
        remote_port: u16,
        /// The port for the browser here. Without it, the first free one from 7570.
        #[arg(long, value_name = "PORT")]
        local_port: Option<u16>,
        /// Only print the address.
        #[arg(long)]
        no_browser: bool,
    },
    /// Show the limit, or change it with --limit, and your name and this computer's with --name
    /// and --device. The limit counts the starts of a command in an hour, the messages of a
    /// conversation that can start it, and the calls of each task (and of a contact's
    /// diagnosis) in an hour. A new name reaches your contacts by itself.
    Settings {
        /// The new limit, from 1 to 1,000. Only the person changes it, never an agent.
        #[arg(long)]
        limit: Option<u32>,
        /// Your new name, as others see it. Only the person changes it, never an agent.
        #[arg(long)]
        name: Option<String>,
        /// The new name of this computer, for example "Laptop".
        #[arg(long)]
        device: Option<String>,
        /// A profile picture: a PNG, JPEG or WebP file of at most 45 KB. Contacts see it.
        #[arg(long, conflicts_with = "no_picture")]
        picture: Option<std::path::PathBuf>,
        /// No profile picture any more.
        #[arg(long)]
        no_picture: bool,
        /// Print one JSON line instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Let a conversation that reached the limit start the command again, for as many
    /// messages as the limit says. The ID is that of any of its messages, as `klopf inbox`
    /// prints it.
    Continue {
        /// The ID of a message of the conversation.
        message_id: String,
    },
    /// Show the version of this Klopf and of the running daemon.
    Version {
        /// Print one JSON line instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Show the own device ID and the state of the endpoint.
    Status {
        /// Print one JSON line instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Create an invite and print the link and the text line.
    Invite {
        /// The invite also needs a PIN, told by phone.
        #[arg(long)]
        pin: bool,
        /// Print one JSON line instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Create a PIN for a linked contact, valid for 10 minutes. Tell it by phone.
    Pin {
        /// Nickname, name, or the first 8 or more characters of the device ID.
        contact: String,
    },
    /// Check a PIN the contact told you.
    Verify {
        /// Nickname, name, or the first 8 or more characters of the device ID.
        contact: String,
        /// The six digits.
        #[arg(long)]
        pin: String,
    },
    /// Ask a contact's agent for a folder.
    Ask {
        /// Your agent that asks.
        #[arg(long)]
        from: String,
        /// The contact's agent as contact/agent, for example ben/books.
        to: String,
        /// What the folder is for. Several words are joined with spaces.
        #[arg(num_args = 0.., trailing_var_arg = true)]
        note: Vec<String>,
    },
    /// List what waits for your OK: messages, asks, task proposals, amendments, ends and calls.
    Held,
    /// Send one held item. The number comes from `klopf held`, for example m12 or a3.
    Release { n: String },
    /// Discard one held item. The number comes from `klopf held`.
    Discard { n: String },
    /// Pass one held incoming message on to its agent. The number comes from `klopf held`,
    /// for example i7.
    Pass { n: String },
    /// Change a contact's switches.
    Contact {
        #[command(subcommand)]
        command: ContactCommand,
    },
    /// Print new messages for Claude Code's prompt hook. Never waits, always exits with 0.
    Hook {
        #[arg(long)]
        agent: String,
    },
    /// Link with an invite, or knock at an address.
    Link {
        /// An invite or address, as a link or as a text line.
        target: String,
        /// Print one JSON line instead of text. Asks for no PIN: check it with `klopf verify`.
        #[arg(long)]
        json: bool,
    },
    /// List contacts and pending knocks.
    Contacts {
        /// Print one JSON line instead of text: all contacts as an array.
        #[arg(long)]
        json: bool,
    },
    /// List the agents a contact shows you, as JSON lines. Asks the contact's computer.
    Agents {
        /// Nickname, name, or the first 8 or more characters of the device ID.
        contact: String,
    },
    /// Print the state of a message, fetch or ask you sent, as one JSON line.
    Request {
        /// The ID that send, fetch, ask or a task command (call, propose, amend, end) printed.
        id: String,
    },
    /// Open the door for someone who knocked.
    Accept {
        /// Nickname, name, or the first 8 or more characters of the device ID.
        contact: String,
    },
    /// Decline a knock.
    Decline {
        /// Nickname, name, or the first 8 or more characters of the device ID.
        contact: String,
    },
    /// Block a device: its knocks get no answer.
    Block {
        /// Nickname, name, or the first 8 or more characters of the device ID.
        contact: String,
    },
    /// Send a message from one of your agents to a contact's agent.
    Send {
        /// Your agent that sends.
        #[arg(long)]
        from: String,
        /// The receiver as contact/agent, for example ben/books, or the contact alone, ben, to
        /// write to Ben in person.
        to: String,
        /// The message. Several words are joined with spaces.
        #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
        text: Vec<String>,
        /// The ID of the message this one answers.
        #[arg(long)]
        reply_to: Option<String>,
        /// Say that what the message asked for did not work. Only with --reply-to; the text says why.
        #[arg(long, requires = "reply_to")]
        failed: bool,
        /// Point to a file in a folder `--from` shares with the receiver: <label>/<path>.
        #[arg(long = "ref", value_name = "LABEL/PATH")]
        file_ref: Option<String>,
        /// Stop trying to deliver after this time, from 1m to 24h, for example 30m, 2h or 1d.
        /// Default 24 hours.
        #[arg(long, value_name = "TIME")]
        deadline: Option<String>,
    },
    /// List a folder a contact shares, as JSON lines.
    Ls {
        /// Your agent the folder is shared with.
        #[arg(long)]
        agent: String,
        /// contact/agent/label, then a path inside the folder if you like. A folder the person
        /// shares directly: contact/label.
        target: String,
    },
    /// Fetch one file from a folder a contact shares and print its local path.
    Fetch {
        /// Your agent the folder is shared with.
        #[arg(long)]
        agent: String,
        /// contact/agent/label/path, or contact/label/path for a folder the person shares directly.
        target: String,
    },
    /// Print new messages for an agent as JSON lines.
    Inbox {
        #[arg(long)]
        agent: String,
        /// Wait up to this many seconds when there is nothing new, at most 60.
        #[arg(long, default_value_t = 0)]
        wait: u64,
    },
    /// Run Klopf's MCP server for an agent on this computer, over stdio. The agent is added,
    /// hidden, if it is new.
    ///
    /// Such an agent is Claude Code or Codex. `klopf agent connect <name>` prints the line for your
    /// client. The Claude app, also on your phone, cannot use this one: it has a server of its own,
    /// see `klopf app`.
    Mcp {
        /// The name of the agent. Not the one of an app.
        #[arg(long)]
        agent: String,
    },
    /// Share a folder with a contact's agent, for 30 days unless you choose otherwise.
    Share {
        /// The folder to share.
        folder: PathBuf,
        /// The folder's name for the other side: lowercase letters, digits and dashes.
        #[arg(long = "as", value_name = "LABEL")]
        label: String,
        /// contact/agent, or the contact alone for all of its agents.
        #[arg(long, value_name = "CONTACT[/AGENT]")]
        with: String,
        /// Your agent that shares. Needed when this computer has more than one.
        #[arg(long)]
        agent: Option<String>,
        /// End after this many days.
        #[arg(long, conflicts_with_all = ["until", "no_end"])]
        days: Option<u32>,
        /// End at the end of this day, written as 2027-01-06.
        #[arg(long, conflicts_with = "no_end")]
        until: Option<String>,
        /// Share without an end date.
        #[arg(long)]
        no_end: bool,
        /// A path inside the folder that needs your OK before it is read. Any number of times.
        #[arg(long, value_name = "PATH")]
        ask: Vec<String>,
        /// A path inside the folder that is not shared. Any number of times.
        #[arg(long, value_name = "PATH")]
        hide: Vec<String>,
    },
    /// List the folders you share, or with --received the ones others share with you.
    Shares {
        #[arg(long)]
        received: bool,
        /// Print what klopf_shares gives this agent, as one JSON line.
        #[arg(long, conflicts_with = "received")]
        agent: Option<String>,
    },
    /// Set a new end date for a shared folder; a share that ended is active again.
    Extend {
        label: String,
        /// Nickname, name, or the first 8 or more characters of the device ID.
        #[arg(long)]
        with: String,
        #[arg(long)]
        days: u32,
        /// Your agent that shares, when two of them share a folder under this name.
        #[arg(long)]
        agent: Option<String>,
    },
    /// Stop sharing a folder now.
    Unshare {
        label: String,
        /// Nickname, name, or the first 8 or more characters of the device ID.
        #[arg(long)]
        with: String,
        /// Your agent that shares, when two of them share a folder under this name.
        #[arg(long)]
        agent: Option<String>,
    },
    /// List the reads, proposals and calls that wait for your OK.
    Approvals,
    /// Allow one waiting read once, approve a proposal, or run a waiting call. The number
    /// comes from `klopf approvals`.
    Allow {
        n: i64,
        /// For a proposal of a task, required: its changes run right away (now) or each
        /// waits for your OK (ask).
        #[arg(long, value_parser = ["now", "ask"])]
        changes: Option<String>,
        /// For a proposal with new tools that only read: the contact may run them at any
        /// time, without a task.
        #[arg(long)]
        looks: bool,
    },
    /// Decline one waiting read, proposal or call. The number comes from `klopf approvals`.
    Deny { n: i64 },
    /// Decide proposals and waiting calls in this console, one at a time, as in the web UI: for a
    /// computer without a screen, through SSH. Needs a person at a terminal; Ctrl-C ends
    /// watching and decides nothing.
    Watch {
        /// Only this contact's items. Nickname, name, or the first 8 or more characters of
        /// the device ID.
        #[arg(long)]
        contact: Option<String>,
    },
    /// List the tasks here, newest first.
    Tasks {
        /// Print one JSON line.
        #[arg(long)]
        json: bool,
    },
    /// Show the tools a contact may use here; with a tool, its program. With --remove, take the
    /// tool away from the contact.
    Toolbox {
        /// Nickname, name, or the first 8 or more characters of the device ID.
        contact: String,
        /// One tool: print its program.
        tool: Option<String>,
        /// Another version of the tool's program, by its sha256: print it and what changed.
        #[arg(long, value_name = "SHA256", requires = "tool")]
        version: Option<String>,
        /// Take the tool out of the toolbox: the contact can no longer run it. A task that uses
        /// it must end first. The contact can propose it again, and you decide again.
        #[arg(long, requires = "tool", conflicts_with_all = ["version", "json"])]
        remove: bool,
        /// Print JSON instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Tasks: propose, amend, end and call them at a contact; show, lock, end and export the
    /// ones here.
    Task {
        #[command(subcommand)]
        command: TaskCommand,
    },
    /// List receipts of files you served and fetched.
    Receipts {
        /// Nickname, name, or the first 8 or more characters of the device ID.
        #[arg(long)]
        contact: Option<String>,
    },
    /// Show, export or check one receipt.
    Receipt {
        #[command(subcommand)]
        command: ReceiptCommand,
    },
    /// Connect the Claude app, also on your phone, as one more agent of yours.
    ///
    /// It calls Klopf over the internet, at an address that you set up, with a key. An AI program
    /// on this computer, such as Claude Code or Codex, needs none of this: see `klopf mcp`.
    App {
        #[command(subcommand)]
        command: AppCommand,
    },
    /// Add an agent, or choose who sees it.
    Agent {
        #[command(subcommand)]
        command: AgentCommand,
    },
}

#[derive(Subcommand)]
enum ServiceCommand {
    /// Install the service and start the daemon under it. Again after an update of Klopf or
    /// of your PATH: the service keeps the PATH of the shell that installs it.
    Install {
        /// Print one JSON line instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Stop the daemon and remove the service. Your data stays.
    Remove,
    /// Stop the daemon and start it again under the service.
    Restart,
    /// Show whether the service is installed and the daemon runs.
    Status,
}

#[derive(Subcommand)]
enum TaskCommand {
    /// Propose tools or a task to a contact: a JSON file with "tools" and "remove", and for
    /// a task "name", "purpose", "days" and "ops". The answer arrives in the inbox of --from.
    Propose {
        /// Your agent that sends; it shares the folder with the programs with <contact>/tasks.
        #[arg(long)]
        from: String,
        /// Nickname, name, or the first 8 or more characters of the device ID.
        contact: String,
        /// The proposal, a JSON file. Not needed to only take tools away with --remove.
        #[arg(required_unless_present = "remove")]
        file: Option<PathBuf>,
        /// Ask them to take this tool of yours away, by its name. Any number of times.
        #[arg(long, value_name = "TOOL")]
        remove: Vec<String>,
    },
    /// Read the toolbox a contact keeps for you, as JSON.
    Tools {
        /// Your agent that asks.
        #[arg(long)]
        from: String,
        /// Nickname, name, or the first 8 or more characters of the device ID.
        contact: String,
    },
    /// Call an operation of a contact's task or diagnosis and wait for the answer. Prints the
    /// output; exits with 1 if the call failed or was refused, and with 2 if it has no answer
    /// yet or is held: the answer then arrives in the inbox, so do not call again.
    Call {
        /// Your agent that calls; the answer replies to it.
        #[arg(long)]
        from: String,
        /// <contact>/<agent>: a task's agent as its approval named it, such as
        /// anna/ben-proj-123, or <contact>/diagnose for the diagnosis.
        to: String,
        /// The operation; help lists them.
        op: String,
        /// The values, each as param=value.
        #[arg(value_name = "PARAM=VALUE")]
        params: Vec<String>,
        /// The call's deadline, such as 15m, 2h or 1d, at most 24 hours. Default 15 minutes.
        #[arg(long, value_name = "TIME")]
        deadline: Option<String>,
        /// Wait up to this many seconds for the answer, at most 600. Later, it arrives in the
        /// inbox of --from.
        #[arg(long, default_value_t = 60)]
        wait: u64,
        /// Print the request ID and the whole answer as one JSON line.
        #[arg(long)]
        json: bool,
    },
    /// Amend a task you proposed: a JSON file with the whole new "ops" and, if you like, "days"
    /// more. The answer arrives in the inbox of --from.
    Amend {
        /// Your agent that proposed the task.
        #[arg(long)]
        from: String,
        /// <contact>/<task name>, as you proposed it, such as anna/proj-123.
        to: String,
        /// The amendment, a JSON file.
        file: PathBuf,
    },
    /// End a task: here, <agent> as `klopf tasks` lists it; at a contact, --from and
    /// <contact>/<task name>.
    End {
        /// Your agent that proposed the task, for a task at a contact.
        #[arg(long)]
        from: Option<String>,
        /// <agent> here, or <contact>/<task name>, such as anna/proj-123.
        task: String,
    },
    /// Remove an ended task here, with its timeline and the folder its programs ran in, with all
    /// files in it. `klopf task export` keeps a copy of the timeline, not of the files.
    #[command(visible_alias = "delete")]
    Remove {
        /// The task's agent, as `klopf tasks` lists it.
        agent: String,
    },
    /// Write the evidence of a task as one JSON file: the task, every program version with who
    /// delivered and approved it, and the timeline with the outputs.
    Export {
        /// The task's agent, as `klopf tasks` lists it.
        agent: String,
        /// The file to write. Default: <agent>.json in the current folder.
        #[arg(long)]
        out: Option<PathBuf>,
    },
    /// Read a task here, or the diagnosis, with its timeline: every call and every change.
    Show {
        /// The task's agent, or diagnose.
        agent: String,
        /// For diagnose: only this contact (nickname, name, or the first 8 or more characters
        /// of the device ID). A task belongs to one contact already.
        #[arg(long)]
        contact: Option<String>,
        /// Print one JSON line.
        #[arg(long)]
        json: bool,
    },
    /// Lock a task, or with --contact everything from a contact: no call runs; a running
    /// program ends.
    Lock {
        /// The task's agent.
        #[arg(required_unless_present = "contact", conflicts_with = "contact")]
        agent: Option<String>,
        /// Nickname, name, or the first 8 or more characters of the device ID.
        #[arg(long)]
        contact: Option<String>,
    },
    /// Unlock a task, or with --contact a contact you locked.
    Unlock {
        /// The task's agent.
        #[arg(required_unless_present = "contact", conflicts_with = "contact")]
        agent: Option<String>,
        /// Nickname, name, or the first 8 or more characters of the device ID.
        #[arg(long)]
        contact: Option<String>,
    },
}

#[derive(Subcommand)]
enum ContactCommand {
    /// "Ben may propose tasks": on or off. On shows Ben your agent tasks; only for a contact
    /// you checked a PIN with.
    Tasks {
        /// Nickname, name, or the first 8 or more characters of the device ID.
        contact: String,
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// Choose the read tools of a contact's toolbox it may run at any time, through the agent
    /// diagnose. A list replaces the one before; --add and --remove change it; --none empties it.
    Diagnose {
        /// Nickname, name, or the first 8 or more characters of the device ID.
        contact: String,
        /// Tool names from `klopf toolbox <contact>`; only read tools.
        #[arg(required_unless_present_any = ["none", "add", "remove"], conflicts_with_all = ["none", "add", "remove"])]
        tools: Vec<String>,
        /// One more read tool; the others stay. Any number of times.
        #[arg(long, value_name = "TOOL", conflicts_with = "none")]
        add: Vec<String>,
        /// One tool less; the others stay. Any number of times.
        #[arg(long, value_name = "TOOL", conflicts_with = "none")]
        remove: Vec<String>,
        /// No tool: the contact no longer sees diagnose.
        #[arg(long)]
        none: bool,
    },
    /// The longest task a contact may propose: 1 to 365 days. New contacts: 7.
    MaxDays {
        /// Nickname, name, or the first 8 or more characters of the device ID.
        contact: String,
        #[arg(value_parser = clap::value_parser!(u32).range(1..=365))]
        days: u32,
    },
    /// "Get files from Ben without asking me": on or off. On, Klopf gets the file a message brings
    /// at once, for you and for your agents, with the usual checks.
    GetFiles {
        /// Nickname, name, or the first 8 or more characters of the device ID.
        contact: String,
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
    /// "Show me messages from Ben before my agents get them": on or off.
    HoldIncoming {
        /// Nickname, name, or the first 8 or more characters of the device ID.
        contact: String,
        #[arg(value_parser = ["on", "off"])]
        state: String,
    },
}

#[derive(Subcommand)]
enum ReceiptCommand {
    /// Show one receipt. With --json, save it to a file for `klopf receipt verify`.
    Show {
        /// The receipt ID, or its first 8 or more characters.
        id: String,
        #[arg(long)]
        json: bool,
    },
    /// Check an exported receipt. Needs no daemon and no contact.
    Verify { file: PathBuf },
}

#[derive(Subcommand)]
enum AppCommand {
    /// Let apps reach this Klopf, through an address on the internet that you set up with
    /// Tailscale Funnel, NetBird or a proxy of your own. Only the apps' way in is there, never
    /// the web UI.
    Reach {
        /// The address on the internet, such as https://klopf.example.org. Left out: the one
        /// from before.
        #[arg(long, value_name = "HTTPS-ADDRESS")]
        address: Option<String>,
        /// Where your tunnel or proxy finds Klopf: an address of this computer, on loopback or in
        /// a private network, and a port. Left out: the one from before, at first 127.0.0.1:7560.
        #[arg(long, value_name = "IP:PORT")]
        listen: Option<String>,
    },
    /// Close the apps' way in. The apps and their keys stay.
    Off,
    /// Add an app as a new agent and print its key, once.
    Add {
        /// The name of its agent, a new one, such as claude-app.
        name: String,
        /// Whose app it is: claude.
        #[arg(long = "for", value_name = "PROVIDER")]
        provider: String,
        /// A contact the app is for. With them it may do what you may do: write, read the folders
        /// they share, use the tools they allowed you. Any number of contacts.
        #[arg(long, value_name = "CONTACT", required = true, num_args = 1..)]
        to: Vec<String>,
        /// Ask me before it sends: each of its messages waits until you send it in Klopf. Left
        /// out: they go at once.
        #[arg(long)]
        ask_first: bool,
        /// The key ends after this many days. Left out: 90.
        #[arg(long, conflicts_with = "no_end")]
        days: Option<u32>,
        /// The key works until you remove the app.
        #[arg(long)]
        no_end: bool,
    },
    /// List the apps, and whether they can reach this Klopf.
    List {
        /// One JSON line instead of text.
        #[arg(long)]
        json: bool,
    },
    /// Make a new key for an app and print it, once. The old one ends now.
    Key {
        /// The name of the app, as `klopf app list` shows it.
        name: String,
    },
    /// Disconnect an app: its key ends now, no contact sees its agent, and the files it gave are no
    /// longer shared. Its messages stay.
    Remove {
        /// The name of the app, as `klopf app list` shows it.
        name: String,
    },
}

#[derive(Subcommand)]
enum AgentCommand {
    /// Add an agent. It is hidden until you show it to someone.
    Add {
        /// 1 to 32 characters: lowercase letters, digits and dashes, starting with a letter or
        /// digit.
        name: String,
        #[arg(long, default_value = "")]
        description: String,
        #[command(flatten)]
        on: OnMessageArgs,
    },
    /// Print the lines that connect an agent: for Claude Code, for Codex, and the JSON for
    /// other MCP clients.
    Connect { name: String },
    /// Change what happens when a message for an agent arrives.
    Set {
        name: String,
        #[command(flatten)]
        on: OnMessageArgs,
    },
    /// List the agents on this computer: who sees each one and what a message does.
    List {
        /// One JSON line per agent instead of text.
        #[arg(long)]
        json: bool,
    },
    /// List the last runs of an agent's command.
    Runs {
        name: String,
        /// How many runs, newest first.
        #[arg(long, default_value_t = 10)]
        limit: u32,
    },
    /// Resume an agent's command after the brake paused it.
    Resume { name: String },
    /// Delete an agent. Your contacts no longer see or reach it, and the folders it shares are
    /// no longer shared. Its messages stay in Activity.
    #[command(visible_alias = "delete")]
    Remove { name: String },
    /// Make an agent visible to a contact, or to all contacts.
    Show {
        name: String,
        /// Nickname, name, or the first 8 or more characters of the device ID.
        #[arg(long, required_unless_present = "to_all", conflicts_with = "to_all")]
        to: Option<String>,
        #[arg(long)]
        to_all: bool,
    },
    /// Hide an agent again from a contact, or from all contacts.
    Hide {
        name: String,
        /// Nickname, name, or the first 8 or more characters of the device ID.
        #[arg(long, required_unless_present = "from_all", conflicts_with = "from_all")]
        from: Option<String>,
        #[arg(long)]
        from_all: bool,
    },
}

/// "When a message arrives", for `klopf agent add` and `klopf agent set`.
#[derive(clap::Args)]
struct OnMessageArgs {
    /// Messages wait in the agent's inbox. The default.
    #[arg(long, conflicts_with_all = ["notify", "on_message"])]
    nothing: bool,
    /// You get a notice when a message for the agent arrives.
    #[arg(long, conflicts_with = "on_message")]
    notify: bool,
    /// Run a command when a message arrives. Give the command and its arguments after `--`;
    /// left out, the agent's current command stays. No shell reads it.
    #[arg(long = "on-message")]
    on_message: bool,
    /// The working directory of the command, as a full path. Left out: the current one, or your
    /// home directory for an agent that had no command yet.
    #[arg(long)]
    cwd: Option<String>,
    /// A contact who may start the command, verified with a PIN. Any number of times: the
    /// list replaces the current one, so name every contact who may. `own` (your other
    /// agents) is kept but has no effect yet. Left out: the current choice, or nobody for an
    /// agent that had no command yet.
    #[arg(long = "from", value_name = "CONTACT")]
    from: Vec<String>,
    /// End a run after this many minutes, 1 to 120. Left out: the current number, or 15 for an
    /// agent that had no command yet.
    #[arg(long)]
    minutes: Option<i64>,
    /// The command and its arguments.
    #[arg(last = true, value_name = "COMMAND")]
    command: Vec<String>,
}

impl OnMessageArgs {
    /// Options of a command given without `--on-message`. clap's `requires` cannot say this:
    /// it counts a flag that was left out as given.
    fn misplaced(&self) -> bool {
        !self.on_message
            && (self.cwd.is_some() || !self.from.is_empty() || self.minutes.is_some() || !self.command.is_empty())
    }

    /// The update these flags ask for, or `None` without a level flag.
    fn update(self) -> Option<klopf::daemon::agents::OnMessageUpdate> {
        use klopf::{
            daemon::agents::{OnMessageUpdate, TriggersUpdate},
            store::Level,
        };
        if self.on_message {
            let triggers = (!self.from.is_empty()).then(|| TriggersUpdate {
                own: self.from.iter().any(|f| f == "own"),
                contacts: self.from.into_iter().filter(|f| f != "own").collect(),
            });
            return Some(OnMessageUpdate {
                level: Level::Command,
                command: (!self.command.is_empty()).then_some(self.command),
                cwd: self.cwd,
                triggers,
                run_minutes: self.minutes,
                tell_progress: None,
            });
        }
        if self.notify {
            return Some(OnMessageUpdate::level(Level::Notify));
        }
        self.nothing.then(|| OnMessageUpdate::level(Level::Nothing))
    }
}

/// `klopf --version`: the version, and the commit when the build was given one in
/// `KLOPF_COMMIT`, as the release builds are. A build from the crate knows only the version.
fn version_line() -> &'static str {
    match option_env!("KLOPF_COMMIT").filter(|c| !c.is_empty()) {
        Some(commit) => format!("{} ({})", klopf::VERSION, &commit[..commit.len().min(12)]).leak(),
        None => klopf::VERSION,
    }
}

fn main() {
    klopf::client::set_service_check(autostart::serves_here);
    // A usage error ends with exit code 1 like every other error; 2 belongs to
    // `klopf task call` (sent, no answer yet). Help and version keep 0.
    let usage = |e: clap::Error| -> ! {
        let _ = e.print();
        std::process::exit(if e.use_stderr() { 1 } else { 0 })
    };
    let matches = Cli::command().version(version_line()).try_get_matches().unwrap_or_else(|e| usage(e));
    let cli = Cli::from_arg_matches(&matches).unwrap_or_else(|e| usage(e));
    if let Command::Hook { agent } = &cli.command {
        // Exit code 0 in every case: a person's prompt must never be blocked by Klopf.
        hook(cli.data_dir.clone(), cli.port, agent);
        return;
    }
    let rt = tokio::runtime::Runtime::new().expect("starting the tokio runtime");
    if let Err(e) = rt.block_on(run(cli)) {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    // Checking a receipt needs nothing of this computer's Klopf.
    if let Command::Receipt { command: ReceiptCommand::Verify { file } } = &cli.command {
        return verify_receipt(file);
    }
    let data_dir = match cli.data_dir {
        Some(d) => d,
        None => files::default_data_dir()?,
    };
    let client = || Client::new(&data_dir, cli.port);
    match cli.command {
        Command::Setup { name, device, json } => setup::setup(&data_dir, cli.port, name, device, json).await,
        Command::Service { command } => match command {
            ServiceCommand::Install { json } => autostart::cmd_install(&data_dir, cli.port, json).await,
            ServiceCommand::Remove => autostart::cmd_remove(&data_dir, cli.port).await,
            ServiceCommand::Restart => autostart::cmd_restart(&data_dir, cli.port).await,
            ServiceCommand::Status => autostart::cmd_status(&data_dir, cli.port).await,
        },
        Command::Daemon { foreground: true, background } => daemon(data_dir.clone(), cli.port, background).await,
        Command::Daemon { foreground: false, .. } => service::start(&data_dir, cli.port).await,
        Command::Stop => service::stop(&data_dir, cli.port).await,
        Command::Logs { lines, follow } => service::logs(&data_dir, lines, follow).await,
        Command::Status { json } => status(data_dir.clone(), cli.port, json).await,
        Command::Open { computer, remote_port, local_port, no_browser } => {
            klopf::open::run(klopf::open::Options { computer, remote_port, local_port, browser: !no_browser }).await
        }
        Command::Version { json } => version(&data_dir, cli.port, json).await,
        Command::Continue { message_id } => {
            let answer: serde_json::Value =
                client()?.post(&format!("/conversations/{message_id}/continue"), &serde_json::json!({})).await?;
            println!("{}", answer["message"].as_str().unwrap_or_default());
            Ok(())
        }
        Command::Settings { limit, name, device, picture, no_picture, json } => {
            let c = client()?;
            let mut said_picture = None;
            if let Some(path) = &picture {
                let bytes = std::fs::read(path).map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?;
                let _: klopf::daemon::settings::Settings = c.put_bytes("/settings/picture", bytes).await?;
                said_picture = Some(text::PICTURE_SAVED);
            } else if no_picture {
                let _: klopf::daemon::settings::Settings = c.delete("/settings/picture").await?;
                said_picture = Some(text::PICTURE_REMOVED);
            }
            let before: klopf::daemon::settings::Settings = c.get("/settings").await?;
            let mut update = serde_json::Map::new();
            if let Some(n) = limit {
                update.insert("limit".into(), n.into());
            }
            if let Some(n) = &name {
                update.insert("name".into(), n.as_str().into());
            }
            if let Some(d) = &device {
                update.insert("deviceLabel".into(), d.as_str().into());
            }
            let after: klopf::daemon::settings::Settings =
                if update.is_empty() { before.clone() } else { c.put("/settings", &update).await? };
            if json {
                println!(
                    "{}",
                    serde_json::json!({
                        "limit": after.limit, "name": after.name, "device": after.device_label, "picture": after.picture
                    })
                );
                return Ok(());
            }
            let renamed = (before.name != after.name || before.device_label != after.device_label).then(|| {
                text::renamed(after.name.as_deref().unwrap_or(""), after.device_label.as_deref().unwrap_or(""))
            });
            match limit {
                None if renamed.is_none() && (name.is_some() || device.is_some()) => {
                    println!("{}", text::NAME_UNCHANGED)
                }
                None if renamed.is_none() && said_picture.is_some() => {}
                None if renamed.is_none() => println!("{}", text::limit_line(after.limit)),
                None => {}
                Some(_) if before.limit == after.limit => println!("{}", text::limit_unchanged(after.limit)),
                Some(_) => println!("{}", text::limit_changed(before.limit, after.limit)),
            }
            if let Some(line) = renamed {
                println!("{line}");
            }
            if let Some(line) = said_picture {
                println!("{line}");
            }
            Ok(())
        }
        Command::Invite { pin, json } => {
            let c = client()?;
            let i = if pin { c.invite_with_pin().await? } else { c.invite().await? };
            if json {
                println!("{}", serde_json::to_string(&i)?);
                return Ok(());
            }
            println!("Send one of these to the other person, through any messenger:\n");
            println!("  {}", i.url);
            println!("  {}\n", i.text);
            println!("{}", text::INVITE_VALID);
            if let Some(pin) = i.pin.as_deref() {
                println!("\n{}", text::invite_pin(&klopf::proto::pin::spaced(pin)));
            }
            Ok(())
        }
        Command::Link { target, json } => link(&client()?, &target, json).await,
        Command::Pin { contact } => {
            let p = client()?.contact_pin(&contact).await?;
            println!("{}", text::contact_pin(&klopf::proto::pin::spaced(&p.pin)));
            Ok(())
        }
        Command::Verify { contact, pin } => {
            let v = client()?.verify(&contact, &pin).await?;
            println!("{}", v.message);
            if v.state == "verified" { Ok(()) } else { std::process::exit(1) }
        }
        Command::Ask { from, to, note } => {
            let a = client()?.ask_share(&from, &to, &note.join(" ")).await?;
            match a.state.as_str() {
                "held" => println!("{}", text::WAITING_FOR_YOUR_OK),
                _ => println!("{}", text::ASK_ON_ITS_WAY),
            }
            println!("ID {}", a.id);
            Ok(())
        }
        Command::Held => {
            let list = client()?.held().await?;
            if list.is_empty() {
                println!("{}", text::NOTHING_HELD);
            }
            for h in list {
                let prefix = match h.kind.as_str() {
                    "ask" => "a",
                    "message_in" => "i",
                    _ => "m",
                };
                let n = format!("{prefix}{}", h.seq);
                println!("{n}  {}", terminal_safe(&h.sentence));
                if h.failed {
                    println!("      [{}]", text::DID_NOT_WORK);
                }
                for line in h.text.split('\n') {
                    println!("      {}", terminal_safe(line));
                }
                if let Some(f) = &h.file {
                    match &f.text {
                        Some(t) => {
                            println!("      {}", terminal_safe(&text::held_file(&f.name)));
                            for line in t.lines() {
                                println!("      | {}", terminal_safe(line));
                            }
                        }
                        None => println!("      {}", terminal_safe(&text::held_other_file(&f.name, f.size))),
                    }
                }
            }
            Ok(())
        }
        Command::Release { n } => {
            let (kind, seq) = held_number(&n)?;
            if kind == "message_in" {
                return Err(ClientError::Api(text::NO_SUCH_HELD.into()).into());
            }
            client()?.decide_held(kind, seq, true).await?;
            println!("{}", text::RELEASED);
            Ok(())
        }
        Command::Discard { n } => {
            let (kind, seq) = held_number(&n)?;
            client()?.decide_held(kind, seq, false).await?;
            println!("{}", text::DISCARDED);
            Ok(())
        }
        Command::Pass { n } => {
            let (kind, seq) = held_number(&n)?;
            if kind != "message_in" {
                return Err(ClientError::Api(text::NO_SUCH_HELD.into()).into());
            }
            client()?.decide_held(kind, seq, true).await?;
            println!("{}", text::PASSED_ON);
            Ok(())
        }
        Command::Contact { command: ContactCommand::Tasks { contact, state } } => {
            let on = state == "on";
            let c = client()?.set_may_propose(&contact, on).await?;
            println!("{}", text::may_propose(&c.display_name(), on));
            Ok(())
        }
        Command::Contact { command: ContactCommand::Diagnose { contact, mut tools, add, remove, none: _ } } => {
            let client = client()?;
            if !add.is_empty() || !remove.is_empty() {
                tools = client.toolbox(&contact).await?.diagnosis;
                for r in remove.iter().map(|t| t.trim()) {
                    let Some(i) = tools.iter().position(|t| t == r) else {
                        return Err(ClientError::Api(text::not_in_diagnosis(r)).into());
                    };
                    tools.remove(i);
                }
                tools.extend(add);
            }
            let c = client.set_diagnosis(&contact, &tools).await?;
            // As Klopf stored it: trimmed, once each, sorted.
            let mut stored: Vec<String> = tools.iter().map(|t| t.trim().to_owned()).filter(|t| !t.is_empty()).collect();
            stored.sort();
            stored.dedup();
            println!("{}", text::diagnosis_set(&c.display_name(), &stored));
            Ok(())
        }
        Command::Contact { command: ContactCommand::MaxDays { contact, days } } => {
            let c = client()?.set_max_days(&contact, days).await?;
            println!("{}", text::max_days_set(&c.display_name(), c.max_days));
            Ok(())
        }
        Command::Contact { command: ContactCommand::GetFiles { contact, state } } => {
            let on = state == "on";
            let c = client()?.set_get_files(&contact, on).await?;
            println!("{}", text::getting_files(&c.display_name(), on));
            Ok(())
        }
        Command::Contact { command: ContactCommand::HoldIncoming { contact, state } } => {
            let on = state == "on";
            let c = client()?.set_hold_incoming(&contact, on).await?;
            println!("{}", text::holding_incoming(&c.display_name(), on));
            Ok(())
        }
        Command::Hook { .. } => unreachable!("handled first"),
        Command::Contacts { json } => contacts(&client()?, json).await,
        Command::Agents { contact } => contact_agents(&client()?, &contact).await,
        Command::Request { id } => {
            // Through a JSON value, so `kind` appears once.
            let view = serde_json::to_value(client()?.request(&id).await?)?;
            println!("{}", serde_json::to_string(&view)?);
            Ok(())
        }
        Command::Accept { contact } => {
            let answer = client()?.decide(&contact, "accept").await?;
            println!("{}", answer["message"].as_str().unwrap_or_default());
            Ok(())
        }
        Command::Decline { contact } => {
            let c: Contact = serde_json::from_value(client()?.decide(&contact, "decline").await?)?;
            println!("{}", text::declined_knock(&c.display_name()));
            Ok(())
        }
        Command::Block { contact } => {
            let c: Contact = serde_json::from_value(client()?.decide(&contact, "block").await?)?;
            println!("{}", text::blocked(&c.display_name()));
            Ok(())
        }
        Command::App { command } => app(&client()?, command).await,
        Command::Agent { command } => {
            let connect = klopf::connect::Connect::new(&std::path::absolute(&data_dir)?, cli.port);
            agent(&client()?, &connect, command).await
        }
        Command::Send { from, to, text, reply_to, failed, file_ref, deadline } => {
            let file_ref = match file_ref.as_deref().map(|r| r.split_once('/')) {
                None => None,
                Some(Some((label, path))) => Some((label, path)),
                Some(None) => return Err(ClientError::Api(text::REF_FORM.into()).into()),
            };
            let deadline = match deadline.as_deref().map(klopf::client::parse_deadline) {
                None => None,
                Some(Ok(minutes)) => Some(minutes),
                Some(Err(e)) => return Err(ClientError::Api(e.into()).into()),
            };
            send(&client()?, &from, &to, &text.join(" "), reply_to.as_deref(), failed, file_ref, deadline).await
        }
        Command::Ls { agent, target } => {
            let client = client()?;
            let (from, share, path) = source(&client, &target, false).await?;
            let mut after = None;
            loop {
                let body = ListBody {
                    agent: agent.clone(),
                    from: from.clone(),
                    share: share.clone(),
                    path: path.clone(),
                    after,
                };
                let page = client.list(&body).await?;
                for entry in &page.entries {
                    println!("{}", serde_json::to_string(entry)?);
                }
                match page.next {
                    Some(next) => after = Some(next),
                    None => break Ok(()),
                }
            }
        }
        Command::Fetch { agent, target } => {
            let client = client()?;
            let (from, share, path) = source(&client, &target, true).await?;
            fetch(&client, FetchBody { agent, from, share, path }).await
        }
        Command::Inbox { agent, wait } => {
            for item in client()?.inbox(&agent, wait).await? {
                println!("{}", serde_json::to_string(&item)?);
            }
            Ok(())
        }
        Command::Mcp { agent } => klopf::mcp::run(data_dir.clone(), cli.port, agent).await,
        Command::Share { folder, label, with, agent, days, until, no_end, ask, hide } => {
            let expires = match (days, until, no_end) {
                (_, _, true) => Some(None),
                (_, Some(date), _) => Some(Some(date)),
                (Some(n), _, _) => Some(Some(in_days(n))),
                _ => None,
            };
            let mut exceptions: Vec<Exception> =
                ask.into_iter().map(|path| Exception { path, mode: ExceptionMode::Ask }).collect();
            exceptions.extend(hide.into_iter().map(|path| Exception { path, mode: ExceptionMode::Hide }));
            let (contact, to_agent) = match with.rsplit_once('/') {
                Some((c, a)) => (c.to_owned(), a.to_owned()),
                None => (with, "*".to_owned()),
            };
            let body = CreateGrantBody {
                agent,
                contact,
                to_agent,
                label,
                path: std::path::absolute(&folder)?.to_string_lossy().into_owned(),
                exceptions,
                expires,
                ask_in_return: false,
            };
            share(&client()?, &body).await
        }
        Command::Shares { agent: Some(agent), .. } => {
            println!("{}", serde_json::to_string(&client()?.shares(&agent).await?)?);
            Ok(())
        }
        Command::Shares { received, agent: None } => shares(&client()?, received).await,
        Command::Approvals => {
            let client = client()?;
            let list = client.approvals().await?;
            if list.is_empty() {
                println!("{}", text::NO_APPROVALS);
            }
            for t in client.status().await?.tried_to_propose {
                let who = terminal_safe(&t.who);
                println!("{}", text::tried_to_propose_cli(&who, &short_time(&t.at), &terminal_safe(&t.contact)));
            }
            for a in list {
                if a.kind != "proposal" {
                    println!("{}  {}", a.seq, terminal_safe(&a.text));
                    for o in &a.ops {
                        println!("     {}", terminal_safe(&o.sentence));
                    }
                    for (k, v) in &a.values {
                        println!("     {k}: {}", terminal_safe(v));
                    }
                    continue;
                }
                let mut lines = klopf::watch::proposal_lines(&a).into_iter();
                println!("{}  {}", a.seq, terminal_safe(&lines.next().unwrap_or_default()));
                for line in lines.map(|l| terminal_safe(&l)) {
                    // The operations and tools are indented by two; the notes by none.
                    match line.strip_prefix("  ") {
                        Some(op) => println!("     {op}"),
                        None => println!("   {line}"),
                    }
                }
                for t in a.tools.iter().filter(|t| t.program.as_ref().is_some_and(|p| p.state != "same")) {
                    let sha = &t.program.as_ref().expect("filtered").sha256;
                    println!("   {}", text::show_program_hint(&a.contact, &t.name, sha));
                }
                if a.needs_changes {
                    println!("   {}", text::CHANGES_HINT);
                }
                if !a.looks.is_empty() {
                    println!("   {}", text::looks_hint(&a.looks));
                }
            }
            Ok(())
        }
        Command::Allow { n, changes, looks } => {
            let d = match client()?.decide_approval_with(n, true, changes.as_deref(), looks).await {
                Ok(d) => d,
                Err(ClientError::Api(m)) if m == klopf::daemon::approvals::DecideError::ChangesNeeded.to_string() => {
                    return Err(ClientError::Api(text::CLI_CHANGES_NEEDED.into()).into());
                }
                Err(ClientError::Api(m)) if m == klopf::daemon::approvals::DecideError::ChangesNotHere.to_string() => {
                    return Err(ClientError::Api(text::CLI_CHANGES_NOT_HERE.into()).into());
                }
                Err(e) => return Err(e.into()),
            };
            let sentence = d.sentence();
            println!("{sentence}");
            Ok(())
        }
        Command::Watch { contact } => {
            use std::io::IsTerminal;
            if !std::io::stdin().is_terminal() {
                return Err(ClientError::Api(text::WATCH_NEEDS_TERMINAL.into()).into());
            }
            let client = client()?;
            let contact = match contact {
                Some(c) => Some(client.contact(&c).await?),
                None => None,
            };
            // A line is read only when a prompt wants one, so that the pager gets its keys.
            let (tx, rx) = tokio::sync::mpsc::channel(1);
            let (want, wanted) = std::sync::mpsc::channel::<()>();
            std::thread::spawn(move || {
                let mut stdin = std::io::stdin().lock();
                while wanted.recv().is_ok() {
                    let mut line = String::new();
                    match std::io::BufRead::read_line(&mut stdin, &mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    let line = line.trim_end_matches(['\n', '\r']).to_owned();
                    if tx.blocking_send(line).is_err() {
                        break;
                    }
                }
            });
            let mut input = klopf::watch::Input::on_demand(rx, want);
            let w = klopf::watch::Watch {
                client: &client,
                contact,
                pager: std::io::stdout().is_terminal(),
                every: std::time::Duration::from_secs(1),
            };
            let mut out = std::io::stdout();
            klopf::watch::run(&w, &mut input, &mut out).await?;
            Ok(())
        }
        Command::Tasks { json } => {
            let list = client()?.tasks().await?;
            if json {
                println!("{}", serde_json::to_string(&list)?);
            } else if list.is_empty() {
                println!("{}", text::NO_TASKS);
            }
            if !json {
                for t in list {
                    match &t.rights {
                        Some(rights) => println!("{}  {} {rights}", t.agent, t.sentence),
                        None => println!("{}  {}", t.agent, t.sentence),
                    }
                }
            }
            Ok(())
        }
        Command::Deny { n } => {
            let d = client()?.decide_approval(n, false).await?;
            println!("{}", d.sentence());
            Ok(())
        }
        Command::Toolbox { contact, tool: None, json, .. } => {
            let view = client()?.toolbox(&contact).await?;
            if json {
                println!("{}", serde_json::to_string(&view)?);
                return Ok(());
            }
            if view.tools.is_empty() {
                println!("{}", text::EMPTY_TOOLBOX);
            }
            for t in view.tools {
                println!(
                    "{}  {}  ({})",
                    t.tool.name,
                    terminal_safe(&t.sentence),
                    text::approved_on(&day(&t.approved_at))
                );
            }
            Ok(())
        }
        Command::Toolbox { contact, tool: Some(tool), remove: true, .. } => {
            let client = client()?;
            client.remove_tool(&contact, &tool).await?;
            println!("{}", text::tool_removed(&client.contact(&contact).await?.display_name(), &tool));
            Ok(())
        }
        Command::Toolbox { contact, tool: Some(tool), version, json, remove: false } => {
            let d = client()?.tool(&contact, &tool, version.as_deref()).await?;
            if json {
                println!("{}", serde_json::to_string(&d)?);
                return Ok(());
            }
            if let Some(t) = &d.tool {
                println!("{} {}", t.kind.sign(), terminal_safe(&t.sentence(&Default::default())));
                println!("{} {}", text::RUNS, terminal_safe(&t.run.join(" ")));
            }
            match (&d.diff, &d.program) {
                (Some(diff), _) => {
                    for line in diff {
                        match line {
                            klopf::tasks::toolbox::DiffLine::Same(l) => println!("  {}", terminal_safe(l)),
                            klopf::tasks::toolbox::DiffLine::Removed(l) => println!("- {}", terminal_safe(l)),
                            klopf::tasks::toolbox::DiffLine::Added(l) => println!("+ {}", terminal_safe(l)),
                        }
                    }
                }
                (None, Some(p)) => {
                    print!("{}{}", klopf::watch::safe_lines(p), if p.ends_with('\n') { "" } else { "\n" })
                }
                (None, None) => {}
            }
            Ok(())
        }
        Command::Task { command: TaskCommand::Propose { from, contact, file, remove } } => {
            let mut proposal = match &file {
                Some(file) => json_file(file)?,
                None => serde_json::json!({}),
            };
            // Beside what the file takes away. A file that is no proposal is refused as it is.
            if !remove.is_empty()
                && let Some(p) = proposal.as_object_mut()
                && let Some(list) = p.entry("remove").or_insert_with(|| serde_json::json!([])).as_array_mut()
            {
                list.extend(remove.into_iter().map(Into::into));
            }
            print_sent(&client()?.propose(&from, &contact, &proposal).await?)
        }
        Command::Task { command: TaskCommand::Tools { from, contact } } => {
            let t = client()?.remote_toolbox(&from, &contact).await?;
            println!("{}", serde_json::to_string(&t)?);
            Ok(())
        }
        Command::Task { command: TaskCommand::Call { from, to, op, params, deadline, wait, json } } => {
            let sent = async {
                let mut values = serde_json::Map::new();
                for p in &params {
                    let Some((k, v)) = p.split_once('=') else {
                        let message = text::param_form(p);
                        return Err(ClientError::Coded { code: "bad_call".into(), message, id: None });
                    };
                    values.insert(k.to_owned(), v.into());
                }
                let deadline = match deadline.as_deref().map(klopf::client::parse_deadline) {
                    None => None,
                    Some(Ok(minutes)) => Some(minutes),
                    Some(Err(e)) => {
                        return Err(ClientError::Coded { code: "bad_call".into(), message: e.into(), id: None });
                    }
                };
                client()?.call(&from, &to, &op, &values, deadline, Some(wait)).await
            };
            let r = match sent.await {
                Ok(r) => r,
                // Sent, but no answer yet: it arrives in the inbox. Exit code 2, so that a
                // script does not send the call again under a new request ID. Any other
                // refusal exits with 1; with --json each goes to standard output too.
                Err(ClientError::Coded { code, message, id }) => {
                    let later = code == "no_answer" || code == "held";
                    if json {
                        println!("{}", serde_json::json!({ "code": code, "error": message, "id": id }));
                    } else {
                        eprintln!("{code}: {message}");
                    }
                    std::process::exit(if later { 2 } else { 1 })
                }
                Err(e) => return Err(e.into()),
            };
            if json {
                println!("{}", serde_json::to_string(&r)?);
            } else {
                print_call_answer(&r.answer);
            }
            if r.answer.ok { Ok(()) } else { std::process::exit(1) }
        }
        Command::Task { command: TaskCommand::Show { agent, contact, json } } => {
            let t = client()?.task(&agent, contact.as_deref()).await?;
            if json {
                println!("{}", serde_json::to_string(&t)?);
            } else if t.timeline.is_empty() {
                println!("{}", text::EMPTY_TIMELINE);
            } else {
                if let Some(folder) = t.task.as_ref().and_then(|t| t.folder.as_deref()) {
                    println!("{} {}", text::TASK_FOLDER, terminal_safe(folder));
                }
                for line in &t.timeline {
                    println!("{}  {}", short_time(&line.entry.at), terminal_safe(&line.sentence));
                    // A call: the version that ran and its output, indented.
                    if let Some(sha) = &line.entry.sha256 {
                        println!("       {} {}", text::VERSION_RAN, &sha[..sha.len().min(12)]);
                    }
                    let output = line.entry.answer.as_deref().and_then(klopf::tasks::call::CallAnswer::of);
                    if let Some(out) = output.and_then(|a| a.output).filter(|o| !o.is_empty()) {
                        for l in out.lines() {
                            println!("       │ {}", terminal_safe(l));
                        }
                    }
                }
            }
            Ok(())
        }
        Command::Task { command: cmd @ (TaskCommand::Lock { .. } | TaskCommand::Unlock { .. }) } => {
            let (on, agent, contact) = match cmd {
                TaskCommand::Lock { agent, contact } => (true, agent, contact),
                TaskCommand::Unlock { agent, contact } => (false, agent, contact),
                _ => unreachable!("matched above"),
            };
            match (agent, contact) {
                (_, Some(contact)) => {
                    let c = client()?.set_locked(&contact, on).await?;
                    println!("{}", text::locked_sentence(&c.display_name(), on));
                }
                (Some(agent), None) => {
                    let t = client()?.task_action(&agent, if on { "lock" } else { "unlock" }).await?;
                    println!("{}", t.sentence);
                }
                (None, None) => unreachable!("clap requires one"),
            }
            Ok(())
        }
        Command::Task { command: TaskCommand::Amend { from, to, file } } => {
            let amendment = json_file(&file)?;
            print_sent(&client()?.amend(&from, &to, &amendment).await?)
        }
        Command::Task { command: TaskCommand::End { from: Some(from), task } } => {
            print_sent(&client()?.end_task(&from, &task).await?)
        }
        Command::Task { command: TaskCommand::End { from: None, task } } => {
            if task.contains('/') {
                return Err(ClientError::Api(text::END_NEEDS_FROM.into()).into());
            }
            let t = client()?.task_action(&task, "end").await?;
            println!("{}", t.sentence);
            Ok(())
        }
        Command::Task { command: TaskCommand::Remove { agent } } => {
            client()?.remove_task(&agent).await?;
            println!("{}", text::task_removed(&agent));
            Ok(())
        }
        Command::Task { command: TaskCommand::Export { agent, out } } => {
            let export = client()?.export_task(&agent).await?;
            let out = out.unwrap_or_else(|| PathBuf::from(format!("{agent}.json")));
            std::fs::write(&out, serde_json::to_string_pretty(&export)?)
                .map_err(|e| ClientError::Api(format!("Cannot write {}: {e}", out.display())))?;
            println!("{}", text::exported(&out.display().to_string()));
            Ok(())
        }
        Command::Receipts { contact } => {
            for r in client()?.receipts(contact.as_deref()).await? {
                let file = r.path.rsplit('/').next().unwrap_or(&r.path);
                let sentence = if r.direction == "issued" {
                    text::served_sentence(&format!("{}/{}", r.contact, r.from), file, &r.share)
                } else {
                    text::fetched_sentence(&r.from, file, &format!("{}/{}", r.contact, r.to), &r.share)
                };
                let state = if r.confirmed { text::CONFIRMED } else { text::DELIVERED_NOT_CONFIRMED };
                println!("{}  {sentence}  ({}, {state})", &r.id[..16.min(r.id.len())], day(&r.at));
            }
            Ok(())
        }
        Command::Receipt { command: ReceiptCommand::Show { id, json } } => {
            let export = client()?.receipt(&id).await?;
            if json { save_receipt(&export) } else { print_receipt(&export, false) }
        }
        Command::Receipt { command: ReceiptCommand::Verify { .. } } => unreachable!("handled first"),
        Command::Extend { label, with, days, agent } => {
            let c = client()?;
            let g = find_share(&c, &label, &with, agent.as_deref()).await?;
            let body = ChangeGrantBody { expires: Some(Some(in_days(days))), exceptions: None };
            let g = c.change_grant(&g.id, &body).await?;
            println!("{}: {}.", g.label, text::until(g.expires_at.as_deref().map(day).as_deref()));
            Ok(())
        }
        Command::Unshare { label, with, agent } => {
            let c = client()?;
            let g = find_share(&c, &label, &with, agent.as_deref()).await?;
            let g = c.end_grant(&g.id).await?;
            println!("{}", text::share_ended(&g.label));
            Ok(())
        }
    }
}

/// `m12` or `a3` from `klopf held` as the kind and the number.
fn held_number(n: &str) -> Result<(&'static str, i64)> {
    let (kind, digits) = match n.split_at_checked(1) {
        Some(("m", d)) => ("message", d),
        Some(("a", d)) => ("ask", d),
        Some(("i", d)) => ("message_in", d),
        _ => return Err(ClientError::Api(text::NO_SUCH_HELD.into()).into()),
    };
    let seq = digits.parse().map_err(|_| ClientError::Api(text::NO_SUCH_HELD.into()))?;
    Ok((kind, seq))
}

/// Text from another person's agent, safe to print on a terminal: every control character
/// but the tab is written as an escape such as `\u{1b}`, so no escape sequence reaches the
/// terminal and no carriage return overwrites what the person reads.
use klopf::watch::terminal_safe;

/// The longest `klopf hook` takes before it gives up and prints nothing.
const HOOK_TIME: std::time::Duration = std::time::Duration::from_secs(5);

/// `klopf hook`: new messages as Claude Code's prompt hook output. A stopped daemon, an
/// unknown agent, any error and even a panic print nothing on stdout, and the exit code
/// stays 0. It never waits for messages and gives up after [`HOOK_TIME`].
///
/// It reads without moving the inbox cursor, prints, and only then marks what it printed as
/// read. So a hook that gives up before printing loses no message; one that cannot mark them
/// shows them again at the next prompt.
fn hook(data_dir: Option<PathBuf>, port: u16, agent: &str) {
    use std::io::Write;
    std::panic::set_hook(Box::new(|_| {}));
    let _ = std::panic::catch_unwind(|| {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
        rt.block_on(async {
            let start = tokio::time::Instant::now();
            let (client, json, pos) =
                tokio::time::timeout(HOOK_TIME, hook_output(data_dir, port, agent)).await.ok()?.ok()??;
            let mut out = std::io::stdout().lock();
            writeln!(out, "{json}").ok()?;
            out.flush().ok()?;
            drop(out);
            let left = HOOK_TIME.saturating_sub(start.elapsed()).max(std::time::Duration::from_secs(1));
            let _ = tokio::time::timeout(left, client.mark_read(agent, pos)).await;
            Some(())
        })
    });
}

/// The hook object and the `pos` to mark as read up to, or None without new messages.
async fn hook_output(data_dir: Option<PathBuf>, port: u16, agent: &str) -> Result<Option<(Client, String, i64)>> {
    let data_dir = match data_dir {
        Some(d) => d,
        None => files::default_data_dir()?,
    };
    let client = Client::new(&data_dir, port)?;
    let items = client.peek_inbox(agent).await?;
    let Some(pos) = items.iter().map(|i| i.pos).max() else {
        return Ok(None);
    };
    let mut context = text::HOOK_FIRST_LINE.to_owned();
    for item in &items {
        context.push('\n');
        context.push_str(&serde_json::to_string(item)?);
    }
    let out = serde_json::json!({
        "hookSpecificOutput": { "hookEventName": "UserPromptSubmit", "additionalContext": context }
    });
    Ok(Some((client, serde_json::to_string(&out)?, pos)))
}

/// `klopf link`: asks for the digits when the invite needs a PIN.
async fn link(client: &Client, target: &str, json: bool) -> Result<()> {
    let answer = client.link(target).await?;
    if json {
        println!("{}", serde_json::to_string(&answer)?);
        return Ok(());
    }
    println!("{}", answer.message);
    if answer.outcome != "pin_needed" {
        return Ok(());
    }
    loop {
        eprint!("{}: ", text::PIN_LABEL);
        let mut line = String::new();
        if std::io::stdin().read_line(&mut line)? == 0 {
            std::process::exit(1);
        }
        let v = client.verify(&answer.device_id, line.trim()).await?;
        println!("{}", v.message);
        match (v.state.as_str(), v.tries_left) {
            ("verified", _) => return Ok(()),
            ("pin_wrong", Some(left)) if left > 0 => continue,
            _ => std::process::exit(1),
        }
    }
}

/// The local date `n` days from today, as the API takes it.
fn in_days(n: u32) -> String {
    (chrono::Local::now().date_naive() + chrono::Days::new(n as u64)).format("%Y-%m-%d").to_string()
}

/// A time as a local date, "6 January 2027".
fn day(timestamp: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(timestamp)
        .map(|t| t.with_timezone(&chrono::Local).format("%-d %B %Y").to_string())
        .unwrap_or_default()
}

async fn share(client: &Client, body: &CreateGrantBody) -> Result<()> {
    let contacts = client.contacts().await?;
    let created = client.create_grant(body).await?;
    let g = &created.grant;
    let name = name_of(&contacts, &g.contact);
    if created.made_visible {
        println!("{}", text::agent_hidden_from(&g.own_agent, &name));
    }
    println!("{}", text::shared_folder(&name));
    println!(
        "  {}  {}  {}, {}",
        g.label,
        g.path.as_deref().unwrap_or_default(),
        text::through_for(&g.own_agent, &g.peer_agent, &name),
        text::until(g.expires_at.as_deref().map(day).as_deref())
    );
    if created.skipped > 0 {
        println!("{}", text::left_out(created.skipped));
    }
    Ok(())
}

fn name_of(contacts: &[Contact], device_id: &str) -> String {
    contacts
        .iter()
        .find(|c| c.device_id == device_id)
        .map(Contact::display_name)
        .unwrap_or_else(|| device_id.chars().take(8).collect())
}

async fn shares(client: &Client, received: bool) -> Result<()> {
    let contacts = client.contacts().await?;
    let direction = if received { GrantDirection::Received } else { GrantDirection::Given };
    let list: Vec<Grant> =
        client.grants(direction, None).await?.into_iter().filter(|g| g.state == GrantState::Active).collect();
    if list.is_empty() {
        println!("{}", if received { text::NO_RECEIVED_SHARES } else { text::NO_SHARES });
        return Ok(());
    }
    println!("{}", if received { text::SHARED_WITH_YOU_CLI } else { text::SHARES_TITLE_CLI });
    for g in list {
        let name = name_of(&contacts, &g.contact);
        let until = text::until(g.expires_at.as_deref().map(day).as_deref());
        if received {
            let from = klopf::daemon::messages::address(&name, &g.peer_agent);
            println!("  {}", text::received_share(&g.label, &from, &g.own_agent, &until));
        } else {
            let exceptions = g.exceptions.as_ref().map_or(0, Vec::len);
            let extra =
                if exceptions > 0 { format!(", {}", text::exceptions_count(exceptions)) } else { String::new() };
            println!(
                "  {}  {}  with {}, {}, {until}{extra}",
                g.label,
                g.path.as_deref().unwrap_or_default(),
                name,
                text::through_for(&g.own_agent, &g.peer_agent, &name),
            );
        }
    }
    Ok(())
}

/// The given grant with this label to this contact: an active one first, else the newest.
async fn find_share(client: &Client, label: &str, with: &str, agent: Option<&str>) -> Result<Grant> {
    let mut list: Vec<Grant> = client
        .grants(GrantDirection::Given, Some(with))
        .await?
        .into_iter()
        .filter(|g| g.label == label && agent.is_none_or(|a| a == g.own_agent))
        .collect();
    let active: Vec<&Grant> = list.iter().filter(|g| g.state == GrantState::Active).collect();
    match active.len() {
        1 => return Ok(active[0].clone()),
        0 => {}
        _ => return Err(ClientError::Api(text::CHOOSE_SHARE_AGENT.into()).into()),
    }
    list.sort_by(|a, b| a.updated_at.cmp(&b.updated_at));
    list.pop().ok_or_else(|| ClientError::Api(text::NO_SUCH_SHARE.into()).into())
}

/// The source, label and path of a target. `ben/receipts/…` is a folder Ben shares directly
/// when he shares one named `receipts` and no agent of his is called that; otherwise the
/// target is `contact/agent/label[/path]`.
async fn source(client: &Client, target: &str, needs_path: bool) -> Result<(String, String, String)> {
    if let Some((contact, rest)) = target.split_once('/') {
        let (label, path) = rest.split_once('/').unwrap_or((rest, ""));
        if let Ok(list) = client.grants(GrantDirection::Received, Some(contact)).await {
            let person = list.iter().any(|g| g.peer_agent == klopf::store::PERSON && g.label == label);
            let agent = list.iter().any(|g| g.peer_agent == label);
            if person && !agent && !(needs_path && path.is_empty()) {
                return Ok((contact.to_owned(), label.to_owned(), path.to_owned()));
            }
        }
    }
    split_target(target, needs_path)
}

/// `contact/agent/label[/path]` as the source `contact/agent`, the label and the path.
fn split_target(target: &str, needs_path: bool) -> Result<(String, String, String)> {
    let mut parts = target.splitn(4, '/');
    let (Some(contact), Some(agent), Some(label)) = (parts.next(), parts.next(), parts.next()) else {
        return Err(ClientError::Api(text::TARGET_FORM.into()).into());
    };
    let path = parts.next().unwrap_or_default().to_owned();
    if needs_path && path.is_empty() {
        return Err(ClientError::Api(text::TARGET_FORM.into()).into());
    }
    Ok((format!("{contact}/{agent}"), label.to_owned(), path))
}

/// Starts a fetch and waits until it is final, then prints the local path.
/// `klopf agents`: one JSON line per agent the contact shows, with the `to` that `klopf send`
/// takes. A sentence on stderr when it shows none, so stdout stays JSON.
async fn contact_agents(client: &Client, reference: &str) -> Result<()> {
    let contacts = client.contacts().await?;
    let contact = match find_in(&contacts, reference) {
        Lookup::Found(c) => c,
        Lookup::NotFound => return Err(ClientError::Api(text::NO_SUCH_CONTACT.into()).into()),
        Lookup::Ambiguous => return Err(ClientError::Api(text::AMBIGUOUS_CONTACT.into()).into()),
    };
    let list = client.contact_agents(&contact.device_id).await?;
    if list.is_empty() {
        eprintln!("{}", text::shows_nothing(&contact.display_name()));
    }
    /// One line, `to` first, as `klopf_contacts` writes it.
    #[derive(serde::Serialize)]
    struct Line {
        to: String,
        to_id: String,
        description: String,
    }
    let handle = klopf::daemon::messages::contact_handle(&contacts, &contact.device_id);
    for a in list {
        let line = Line {
            to: format!("{handle}/{}", a.name),
            to_id: format!("{}/{}", contact.device_id, a.name),
            description: a.description,
        };
        println!("{}", serde_json::to_string(&line)?);
    }
    Ok(())
}

async fn fetch(client: &Client, body: FetchBody) -> Result<()> {
    let mut f = client.fetch(&body).await?;
    let mut told = None;
    while !matches!(f.state.as_str(), "done" | "rejected" | "expired") {
        if told.as_ref() != Some(&f.state) {
            eprintln!("{} {} ID {}", f.reason.clone().unwrap_or_default(), text::KEEPS_TRYING, f.id);
            told = Some(f.state.clone());
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        f = match client.request(&f.id).await? {
            RequestView::Fetch(f) => f,
            RequestView::Message(_) | RequestView::Ask(_) => return Err(ClientError::Api(text::INTERNAL.into()).into()),
        };
    }
    match (f.state.as_str(), f.path) {
        ("done", Some(path)) => {
            println!("{path}");
            Ok(())
        }
        _ => Err(ClientError::Api(format!("{}: {}", text::NOT_FETCHED, f.reason.unwrap_or_default())).into()),
    }
}

/// "Klopf keeps trying until 14:30." with the deadline in local time.
fn keeps_trying_until(deadline: &str) -> String {
    let Ok(t) = chrono::DateTime::parse_from_rfc3339(deadline) else {
        return text::KEEPS_TRYING.to_owned();
    };
    let t = t.with_timezone(&chrono::Local);
    text::keeps_trying_until(&t.format("%H:%M").to_string(), t.date_naive() != chrono::Local::now().date_naive())
}

#[allow(clippy::too_many_arguments)]
async fn send(
    client: &Client,
    from: &str,
    to: &str,
    text: &str,
    reply_to: Option<&str>,
    failed: bool,
    file_ref: Option<(&str, &str)>,
    deadline_minutes: Option<i64>,
) -> Result<()> {
    let m = client.send_message_with_ref(from, to, text, reply_to, failed, file_ref, deadline_minutes).await?;
    match m.state.as_str() {
        "done" => println!("{} {}.", text::DELIVERED, text::to_whom(&m.to)),
        "held" => println!("{}", text::WAITING_FOR_YOUR_OK),
        "rejected" => {
            return Err(ClientError::Api(format!("{}: {}", text::NOT_DELIVERED, m.reason.unwrap_or_default())).into());
        }
        _ => println!("{} {}", m.reason.unwrap_or_default(), keeps_trying_until(&m.deadline)),
    }
    println!("ID {}", m.id);
    Ok(())
}

/// The lines of `klopf agent add` and `klopf agent connect`.
fn print_connect(connect: &klopf::connect::Connect, agent: &str) {
    println!("\nConnect your agent with the line for its program:\n");
    println!("Claude Code:\n  {}\n", connect.claude_code(agent));
    println!("Codex:\n  {}\n", connect.codex(agent));
    println!("Other MCP clients, in their configuration:");
    for line in connect.json(agent).lines() {
        println!("  {line}");
    }
    println!("\nThe Klopf tools appear after the program restarts.");
}

/// What a message does for the agent; for a command nobody may start, also what to do.
fn on_message_line(a: &klopf::store::Agent) -> String {
    let line = text::on_message_state(a);
    if line == text::nobody_may_start(&a.name) { format!("{line} {}", text::NOBODY_MAY_START_CLI) } else { line }
}

/// One line of `klopf agent list --json`. Contacts by name; the command only when it is on.
fn agent_json(a: &klopf::store::Agent, name_of: &dyn Fn(&str) -> String) -> serde_json::Value {
    let all = a.visible_to.iter().any(|id| id == klopf::store::ALL);
    let seen: Vec<String> = a.visible_to.iter().filter(|id| *id != klopf::store::ALL).map(|id| name_of(id)).collect();
    let on = &a.on_message;
    let mut v = serde_json::json!({
        "name": a.name,
        "description": a.description,
        "visibleToAll": all,
        "visibleTo": seen,
        "onMessage": on.level.as_str(),
    });
    if on.level == klopf::store::Level::Command {
        v["command"] = serde_json::json!(on.command);
        v["cwd"] = serde_json::json!(on.cwd);
        v["startedBy"] = serde_json::json!(on.triggers.contacts.iter().map(|id| name_of(id)).collect::<Vec<_>>());
        v["paused"] = serde_json::json!(on.paused);
    }
    v
}

async fn app(client: &Client, command: AppCommand) -> Result<()> {
    use klopf::{daemon::apps::ReachUpdate, http::apps::NewApp};
    match command {
        AppCommand::Reach { address, listen } => {
            let r = client.set_app_reach(&ReachUpdate { on: Some(true), address, listen, way: None }).await?;
            println!("{}", text::app_reach_line(&r));
        }
        AppCommand::Off => {
            let r = client.set_app_reach(&ReachUpdate { on: Some(false), ..Default::default() }).await?;
            println!("{}", text::app_reach_line(&r));
        }
        AppCommand::Add { name, provider, to, ask_first, days, no_end } => {
            let days = if no_end { Some(None) } else { days.map(Some) };
            let new = NewApp { name, provider, contacts: to, ask_first, days };
            let a = client.add_app(&new).await?;
            let contacts = client.contacts().await?;
            println!("{}", text::app_line(&a, &|id| name_of(&contacts, id), &day));
            print_app_key(client, &a).await?;
        }
        AppCommand::List { json } => {
            let (apps, reach) = (client.apps().await?, client.app_reach().await?);
            if json {
                println!("{}", serde_json::json!({ "reach": reach, "apps": apps }));
                return Ok(());
            }
            println!("{}", text::app_reach_line(&reach));
            if apps.is_empty() {
                println!("{}", text::NO_APPS);
            }
            let contacts = client.contacts().await?;
            for a in &apps {
                println!("{}", text::app_line(a, &|id| name_of(&contacts, id), &day));
            }
        }
        AppCommand::Key { name } => {
            let a = client.new_app_key(&name).await?;
            println!("{}", text::app_new_key(&a.app.name));
            print_app_key(client, &a).await?;
        }
        AppCommand::Remove { name } => {
            client.remove_app(&name).await?;
            println!("{}", text::app_removed(&name));
        }
    }
    Ok(())
}

/// What to enter in the app. The key is printed here and nowhere else.
async fn print_app_key(client: &Client, a: &klopf::http::apps::AppView) -> Result<()> {
    let reach = client.app_reach().await?;
    println!("\n{}", text::APP_ENTER);
    println!("  {:<15} {}", text::APP_ENTER_ADDRESS, reach.connector.as_deref().unwrap_or(text::APP_NO_ADDRESS_YET));
    println!("  {:<15} authorization", text::APP_ENTER_HEADER);
    println!("  {:<15} Bearer {}", text::APP_ENTER_VALUE, a.key.as_deref().unwrap_or_default());
    println!("\n{}", text::APP_KEY_ONCE);
    if !reach.on {
        println!("{}", text::APP_NOT_REACHABLE_YET);
    }
    Ok(())
}

async fn agent(client: &Client, connect: &klopf::connect::Connect, command: AgentCommand) -> Result<()> {
    let name = match command {
        AgentCommand::Add { name, description, on } => {
            if on.misplaced() {
                return Err(ClientError::Api(text::ON_MESSAGE_OPTIONS.into()).into());
            }
            let a = match on.update() {
                Some(update) => client.add_agent_with(&name, &description, &update).await?,
                None => client.add_agent(&name, &description).await?,
            };
            println!("{}", text::agent_added(&a.name));
            if a.on_message.level != klopf::store::Level::Nothing {
                println!("{}", on_message_line(&a));
            }
            print_connect(connect, &a.name);
            return Ok(());
        }
        AgentCommand::List { json } => {
            let agents = client.agents().await?;
            let contacts = client.contacts().await?;
            let name_of = |id: &str| {
                contacts.iter().find(|c| c.device_id == id).map(|c| c.display_name()).unwrap_or_else(|| id.to_string())
            };
            if json {
                for a in &agents {
                    println!("{}", agent_json(a, &name_of));
                }
            } else if agents.is_empty() {
                println!("{}", text::NO_AGENTS_CLI);
            } else {
                for a in &agents {
                    println!("{}", text::agent_line(a, &name_of));
                }
            }
            return Ok(());
        }
        AgentCommand::Connect { name } => {
            if !client.agents().await?.iter().any(|a| a.name == name) {
                return Err(ClientError::Api(text::NO_SUCH_AGENT.into()).into());
            }
            client.not_an_app(&name).await?;
            print_connect(connect, &name);
            return Ok(());
        }
        AgentCommand::Set { name, on } => {
            if on.misplaced() {
                return Err(ClientError::Api(text::ON_MESSAGE_OPTIONS.into()).into());
            }
            let Some(update) = on.update() else {
                return Err(ClientError::Api(text::SET_NEEDS_LEVEL.into()).into());
            };
            let a = client.set_on_message(&name, &update).await?;
            println!("{}", on_message_line(&a));
            return Ok(());
        }
        AgentCommand::Runs { name, limit } => {
            let runs = client.runs(&name, limit).await?;
            if runs.is_empty() {
                println!("{}", text::NO_RUNS);
            }
            let contacts = client.contacts().await?;
            for r in runs {
                let from =
                    contacts.iter().find(|c| c.device_id == r.started_by).map(|c| c.display_name()).unwrap_or_default();
                let at = chrono::DateTime::parse_from_rfc3339(&r.started_at)
                    .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M:%S").to_string())
                    .unwrap_or_default();
                println!("{at}  {}", text::run_sentence(&r, &from));
            }
            return Ok(());
        }
        AgentCommand::Resume { name } => {
            let a = client.resume_command(&name).await?;
            println!("{}", text::command_resumed(&a.name));
            return Ok(());
        }
        AgentCommand::Remove { name } => {
            client.remove_agent(&name).await?;
            println!("{}", text::agent_deleted(&name));
            return Ok(());
        }
        AgentCommand::Show { ref name, .. } | AgentCommand::Hide { ref name, .. } => name.clone(),
    };
    let Some(agent) = client.agents().await?.into_iter().find(|a| a.name == name) else {
        // Klopf's own agents are not listed: the daemon says why it refuses them.
        client.set_visibility(&name, &[]).await?;
        return Err(ClientError::Api(text::NO_SUCH_AGENT.into()).into());
    };
    let contacts = client.contacts().await?;
    let resolve = |reference: &str| -> Result<String> {
        match find_in(&contacts, reference) {
            Lookup::Found(c) if c.state == ContactState::Accepted => Ok(c.device_id),
            Lookup::Found(_) => Err(ClientError::Api(text::ONLY_LINKED.into()).into()),
            Lookup::NotFound => Err(ClientError::Api(text::NO_SUCH_CONTACT.into()).into()),
            Lookup::Ambiguous => Err(ClientError::Api(text::AMBIGUOUS_CONTACT.into()).into()),
        }
    };
    let list: Vec<String> = match command {
        AgentCommand::Add { .. }
        | AgentCommand::Connect { .. }
        | AgentCommand::List { .. }
        | AgentCommand::Set { .. }
        | AgentCommand::Runs { .. }
        | AgentCommand::Resume { .. }
        | AgentCommand::Remove { .. } => unreachable!(),
        AgentCommand::Show { to_all: true, .. } => vec![ALL.into()],
        AgentCommand::Show { to, .. } => {
            let id = resolve(to.as_deref().unwrap_or_default())?;
            let mut list = agent.visible_to.clone();
            if !agent.visible_to_contact(&id) {
                list.push(id);
            }
            list
        }
        AgentCommand::Hide { from_all: true, .. } => vec![],
        AgentCommand::Hide { from, .. } => {
            let id = resolve(from.as_deref().unwrap_or_default())?;
            if agent.visible_to_all() {
                return Err(ClientError::Api(text::hide_from_one_of_all(&agent.name)).into());
            }
            agent.visible_to.iter().filter(|c| **c != id).cloned().collect()
        }
    };
    let agent = client.set_visibility(&agent.name, &list).await?;
    println!("{}: {}.", agent.name, visibility_sentence(&agent, &contacts));
    Ok(())
}

/// "Visible to Ben and Anna", counting only linked contacts.
fn visibility_sentence(agent: &Agent, contacts: &[Contact]) -> String {
    let names: Vec<String> = contacts
        .iter()
        .filter(|c| c.state == ContactState::Accepted && agent.visible_to.contains(&c.device_id))
        .map(Contact::display_name)
        .collect();
    text::visible_to(agent.visible_to_all(), &names)
}

/// A JSON file given on the command line.
fn json_file(file: &std::path::Path) -> Result<serde_json::Value, ClientError> {
    let body =
        std::fs::read_to_string(file).map_err(|e| ClientError::Api(format!("Cannot read {}: {e}", file.display())))?;
    serde_json::from_str(&body).map_err(|e| ClientError::Coded {
        code: "not_json".into(),
        message: format!("{} is not JSON: {e}", file.display()),
        id: None,
    })
}

/// A proposal, an amendment or an end that was sent, with the answer if it came at once. A
/// refusal exits with 1.
fn print_sent(a: &klopf::http::tasks_api::ProposeAnswer) -> Result<()> {
    use klopf::tasks::proposal::state;
    let Some(answer) = &a.answer else {
        println!("{}", a.message);
        println!("{}", a.id);
        return Ok(());
    };
    if answer.state == state::REFUSED {
        println!("{}", a.id);
        let code = answer.error.clone().unwrap_or_else(|| state::REFUSED.into());
        let reason = answer.reason.clone().unwrap_or_else(|| code.clone());
        let message = text::refused_at_once(&a.to, &terminal_safe(&reason));
        return Err(ClientError::Coded { code, message, id: None }.into());
    }
    println!("{}", text::answered_at_once(&a.to, &terminal_safe(&answer.state)));
    println!("{}", a.id);
    Ok(())
}

async fn contacts(client: &Client, json: bool) -> Result<()> {
    let all = client.contacts().await?;
    if json {
        println!("{}", serde_json::to_string(&all)?);
        return Ok(());
    }
    let short = |id: &str| id.chars().take(8).collect::<String>();
    let label = |c: &Contact| {
        c.device_label.as_deref().filter(|l| !l.is_empty()).map(|l| format!(" ({l})")).unwrap_or_default()
    };
    let knocking: Vec<_> = all.iter().filter(|c| c.state == ContactState::PendingIn).collect();
    let waiting: Vec<_> = all.iter().filter(|c| c.state == ContactState::PendingOut).collect();
    let linked: Vec<_> = all.iter().filter(|c| c.state == ContactState::Accepted).collect();
    if knocking.is_empty() && waiting.is_empty() && linked.is_empty() {
        println!("Nobody here yet. Create an invite with `klopf invite`.");
        return Ok(());
    }
    if !knocking.is_empty() {
        println!("{}", text::KNOCKING_TITLE);
        for c in knocking {
            println!(
                "  {}{}  {}  answer with: klopf accept {}",
                c.display_name(),
                label(c),
                short(&c.device_id),
                short(&c.device_id)
            );
        }
    }
    if !waiting.is_empty() {
        println!("{}", text::WAITING_TITLE);
        for c in waiting {
            println!("  You knocked at {}.", c.display_name());
        }
    }
    if !linked.is_empty() {
        println!("{}", text::CONTACTS_TITLE);
        for c in linked {
            let via = if c.linked_via == Some(LinkedVia::Invite) { "invite" } else { "address" };
            let pin = if c.verified { text::CHECKED_WITH_PIN } else { text::NOT_CHECKED_WITH_PIN };
            let mut facts = vec![format!("linked by {via}"), pin.to_owned()];
            facts.extend(c.may_propose.then(|| text::MAY_PROPOSE_SHORT.to_owned()));
            facts.extend(c.locked.then(|| text::LOCKED_SHORT.to_owned()));
            println!("  {}{}  {}  {}", c.display_name(), label(c), short(&c.device_id), facts.join(", "));
        }
    }
    Ok(())
}

/// `klopf daemon --foreground`, and the process `klopf daemon` starts in the background.
async fn daemon(data_dir: PathBuf, port: u16, background: bool) -> Result<()> {
    use std::io::IsTerminal;
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "klopf=info,iroh=warn".into()),
        )
        .with_writer(std::io::stderr)
        // Colour codes only for a terminal, never into `klopf.log`.
        .with_ansi(std::io::stderr().is_terminal())
        .init();

    // Ctrl-C, SIGTERM (kill, launchd, systemd) or `klopf stop` through the local API. The
    // handlers come first, so a signal during the start is not lost.
    let interrupted = tokio::signal::ctrl_c();
    #[cfg(unix)]
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;
    let daemon = Daemon::start(Config {
        data_dir,
        http_port: port,
        network: Network::Public,
        running_dir: klopf::daemon::running::default_dir().ok(),
        notifier: klopf::daemon::notices::Notifier::System,
        run_timing: Default::default(),
        peer_lookup: Default::default(),
    })
    .await?;
    tracing::info!(pid = std::process::id(), "process");
    // Under launchd or systemd the output goes to the log, where these lines do not belong.
    if !background && std::io::IsTerminal::is_terminal(&std::io::stdout()) {
        println!("Klopf is running.");
        println!("Open the web UI: http://klopf.localhost:{}/", daemon.http_port());
        println!("Press Ctrl-C to stop.");
    }
    #[cfg(unix)]
    let terminated = term.recv();
    tokio::select! {
        r = interrupted => r?,
        _ = terminated => {}
        () = daemon.stop_requested() => {}
    }
    if !background {
        println!("Stopping.");
    }
    daemon.shutdown().await;
    tracing::info!("daemon stopped");
    Ok(())
}

/// `klopf version`: this Klopf, and the daemon's version when one runs. A daemon that does
/// not answer is "not running", with exit code 0: the version of this Klopf is the answer.
async fn version(data_dir: &std::path::Path, port: u16, json: bool) -> Result<()> {
    let commit = option_env!("KLOPF_COMMIT").filter(|c| !c.is_empty()).map(|c| &c[..c.len().min(12)]);
    let daemon = match Client::new(data_dir, port) {
        Ok(c) => match c.status().await {
            Ok(s) => Some(s),
            Err(ClientError::NotStarted | ClientError::NotRunning) => None,
            Err(e) => return Err(e.into()),
        },
        Err(ClientError::NotStarted | ClientError::NotRunning) => None,
        Err(e) => return Err(e.into()),
    };
    if json {
        let daemon = match &daemon {
            Some(s) => serde_json::json!({ "running": true, "version": s.version, "pid": s.pid }),
            None => serde_json::json!({ "running": false }),
        };
        println!("{}", serde_json::json!({ "version": klopf::VERSION, "commit": commit, "daemon": daemon }));
        return Ok(());
    }
    println!("klopf      {}", version_line());
    match daemon {
        Some(s) if s.version.is_empty() => println!("Daemon     older than 0.2.0, PID {}", s.pid),
        Some(s) => println!("Daemon     {}, PID {}", s.version, s.pid),
        None => println!("Daemon     {}", text::VERSION_NO_DAEMON),
    }
    Ok(())
}

async fn status(data_dir: PathBuf, port: u16, json: bool) -> Result<()> {
    if json {
        let answer = match Client::new(&data_dir, port) {
            Ok(c) => c.status().await,
            Err(e) => Err(e),
        };
        let line = match answer {
            Ok(s) => {
                let mut v = serde_json::to_value(&s)?;
                v["running"] = true.into();
                v["log"] = service::log_path(&data_dir).to_string_lossy().into_owned().into();
                v
            }
            Err(ClientError::NotStarted | ClientError::NotRunning) => serde_json::json!({ "running": false }),
            Err(e) => return Err(e.into()),
        };
        println!("{line}");
        if line["running"] == false {
            std::process::exit(1);
        }
        return Ok(());
    }
    let s = Client::new(&data_dir, port)?.status().await?;
    println!("Device ID  {}", s.device_id);
    match (s.name, s.device_label) {
        (Some(name), Some(label)) => println!("Name       {name} ({label})"),
        (Some(name), None) => println!("Name       {name}"),
        _ => println!("Name       not set yet. Run `klopf setup`, or open http://klopf.localhost:{port}/."),
    }
    if s.online {
        println!("Endpoint   online. Others can reach this computer.");
    } else {
        println!("Endpoint   offline. Messages wait in the outbox.");
    }
    println!("Daemon     running, PID {}. Log: {} (klopf logs)", s.pid, service::log_path(&data_dir).display());
    if s.others_can_reach {
        println!("Accounts   {}", text::OTHERS_CAN_REACH);
    }
    Ok(())
}

// ---------- receipts ----------

/// Saves an exported receipt as `klopf-receipt-<first 16 of the ID>.json` in the current
/// folder. An existing file is not overwritten.
fn save_receipt(export: &klopf::proto::receipt::Export) -> Result<()> {
    use std::io::Write;
    let checked = klopf::proto::receipt::check(export).map_err(|e| anyhow::anyhow!("{e}"))?;
    let name = format!("klopf-receipt-{}.json", &checked.id[..16]);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&name)
        .map_err(|e| anyhow::anyhow!("Cannot write {name}: {e}"))?;
    file.write_all((serde_json::to_string_pretty(export)? + "\n").as_bytes())?;
    println!("Saved the receipt to {name}.");
    Ok(())
}

/// Reads an exported receipt from a file and checks it.
fn verify_receipt(path: &std::path::Path) -> Result<()> {
    let raw = std::fs::read(path).map_err(|e| anyhow::anyhow!("Cannot read {}: {e}", path.display()))?;
    let export: klopf::proto::receipt::Export = serde_json::from_slice(&raw)
        .map_err(|_| anyhow::anyhow!("{}", klopf::proto::receipt::CheckError::NotAReceipt))?;
    print_receipt(&export, true)
}

/// Checks a receipt and prints it in words, with both device IDs. Fails if a signature does
/// not verify, and with `strict` also if the acknowledgement is missing.
fn print_receipt(export: &klopf::proto::receipt::Export, strict: bool) -> Result<()> {
    let checked = klopf::proto::receipt::check(export).map_err(|e| anyhow::anyhow!("{e}"))?;
    let b = &checked.body;
    let local = chrono::DateTime::parse_from_rfc3339(&b.at)
        .map(|t| t.with_timezone(&chrono::Local).format("%-d %B %Y, %H:%M:%S").to_string())
        .unwrap_or_else(|_| b.at.clone());
    println!("Receipt {}", checked.id);
    println!("  File:        {}/{}", b.label, b.path);
    println!("  Size:        {}", text::bytes(b.size));
    println!("  SHA-256:     {}", b.sha256);
    println!("  Served by:   agent {}", b.to);
    println!("  Read by:     agent {}", b.from);
    println!("  Time:        {local}");
    println!("  By hand:     {}", if b.approved { "yes, the person allowed this read" } else { "no" });
    println!();
    println!("{}", text::RECEIPT_VERIFIED);
    if checked.acknowledged {
        println!("{}", text::ACK_VERIFIED);
    }
    println!();
    println!("  Serving device:   {}", b.server);
    println!("  Receiving device: {}", b.client);
    println!("{}", text::COMPARE_IDS);
    if !checked.acknowledged {
        if strict {
            anyhow::bail!("{}", text::ACK_MISSING);
        }
        println!("{}", text::ACK_MISSING);
    }
    Ok(())
}

/// A call's answer for a person: the output, or why there is none.
fn print_call_answer(a: &klopf::tasks::call::CallAnswer) {
    if let Some(out) = a.output.as_deref().filter(|o| !o.is_empty()) {
        // From the other person's computer: no escape sequence reaches this terminal.
        print!("{}", klopf::watch::safe_lines(out));
        if !out.ends_with('\n') {
            println!();
        }
    }
    if let Some(ops) = &a.ops {
        for op in ops {
            println!("{}  {}  {}", op.op, op.kind, op.label);
            for (name, p) in &op.params {
                println!("    {name}: {}", p.expected);
            }
        }
    }
    if a.truncated == Some(true) {
        eprintln!("{}", text::OUTPUT_CUT);
    }
    if !a.ok {
        eprintln!("{}", text::call_refused(a));
    }
}

/// `2026-12-10T10:14:03Z` as `2026-12-10 10:14` in local time.
fn short_time(at: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(at)
        .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_else(|_| at.to_owned())
}
