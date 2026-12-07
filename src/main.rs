//! `klopf`: daemon, CLI and (from M5) MCP server in one binary.

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use klopf::{
    DEFAULT_PORT,
    client::{Client, ClientError},
    daemon::{Config, Daemon, Network, files},
    http::text,
    store::{ALL, Agent, Contact, ContactState, LinkedVia, Lookup, find_in},
};

#[derive(Parser)]
#[command(
    name = "klopf",
    version,
    about = "Link your computer with another person's and let your agents exchange messages."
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
    /// Start the daemon and print the address of the web UI.
    Daemon,
    /// Show the own device ID and the state of the endpoint.
    Status,
    /// Create an invite and print the link and the text line.
    Invite,
    /// Link with an invite, or knock at an address.
    Link {
        /// An invite or address, as a link or as a text line.
        target: String,
    },
    /// List contacts and pending knocks.
    Contacts,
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
        /// The receiver as contact/agent, for example ben/books.
        to: String,
        /// The message. Several words are joined with spaces.
        #[arg(required = true, num_args = 1.., trailing_var_arg = true)]
        text: Vec<String>,
        /// The ID of the message this one answers.
        #[arg(long)]
        reply_to: Option<String>,
    },
    /// Print new messages for an agent as JSON lines.
    Inbox {
        #[arg(long)]
        agent: String,
        /// Wait up to this many seconds when there is nothing new, at most 60.
        #[arg(long, default_value_t = 0)]
        wait: u64,
    },
    /// Run the MCP server for an agent over stdio. The agent is added, hidden, if it is new.
    Mcp {
        #[arg(long)]
        agent: String,
    },
    /// Add an agent, or choose who sees it.
    Agent {
        #[command(subcommand)]
        command: AgentCommand,
    },
}

#[derive(Subcommand)]
enum AgentCommand {
    /// Add an agent. It is hidden until you show it to someone.
    Add {
        /// Lowercase letters, digits and dashes, up to 32 characters.
        name: String,
        #[arg(long, default_value = "")]
        description: String,
    },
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

fn main() {
    let cli = Cli::parse();
    let rt = tokio::runtime::Runtime::new().expect("starting the tokio runtime");
    if let Err(e) = rt.block_on(run(cli)) {
        eprintln!("{e:#}");
        std::process::exit(1);
    }
}

async fn run(cli: Cli) -> Result<()> {
    let data_dir = match cli.data_dir {
        Some(d) => d,
        None => files::default_data_dir()?,
    };
    let client = || Client::new(&data_dir, cli.port);
    match cli.command {
        Command::Daemon => daemon(data_dir.clone(), cli.port).await,
        Command::Status => status(data_dir.clone(), cli.port).await,
        Command::Invite => {
            let i = client()?.invite().await?;
            println!("Send one of these to the other person, through any messenger:\n");
            println!("  {}", i.url);
            println!("  {}\n", i.text);
            println!("{}", text::INVITE_VALID);
            Ok(())
        }
        Command::Link { target } => {
            println!("{}", client()?.link(&target).await?.message);
            Ok(())
        }
        Command::Contacts => contacts(&client()?).await,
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
        Command::Agent { command } => agent(&client()?, command).await,
        Command::Send { from, to, text, reply_to } => {
            send(&client()?, &from, &to, &text.join(" "), reply_to.as_deref()).await
        }
        Command::Inbox { agent, wait } => {
            for item in client()?.inbox(&agent, wait).await? {
                println!("{}", serde_json::to_string(&item)?);
            }
            Ok(())
        }
        Command::Mcp { agent } => klopf::mcp::run(data_dir.clone(), cli.port, agent).await,
    }
}

async fn send(client: &Client, from: &str, to: &str, text: &str, reply_to: Option<&str>) -> Result<()> {
    let m = client.send_message(from, to, text, reply_to).await?;
    match m.state.as_str() {
        "done" => println!("{} {}.", text::DELIVERED, text::to_whom(&m.to)),
        "rejected" => {
            return Err(ClientError::Api(format!("{}: {}", text::NOT_DELIVERED, m.reason.unwrap_or_default())).into());
        }
        _ => println!("{} {}", m.reason.unwrap_or_default(), text::KEEPS_TRYING),
    }
    println!("ID {}", m.id);
    Ok(())
}

async fn agent(client: &Client, command: AgentCommand) -> Result<()> {
    let name = match &command {
        AgentCommand::Add { name, description } => {
            let a = client.add_agent(name, description).await?;
            println!("{}", text::agent_added(&a.name));
            return Ok(());
        }
        AgentCommand::Show { name, .. } | AgentCommand::Hide { name, .. } => name.clone(),
    };
    let agent = client
        .agents()
        .await?
        .into_iter()
        .find(|a| a.name == name)
        .ok_or_else(|| ClientError::Api(text::NO_SUCH_AGENT.into()))?;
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
        AgentCommand::Add { .. } => unreachable!(),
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

async fn contacts(client: &Client) -> Result<()> {
    let all = client.contacts().await?;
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
            println!("  {}{}  {}  linked by {via}", c.display_name(), label(c), short(&c.device_id));
        }
    }
    Ok(())
}

async fn daemon(data_dir: PathBuf, port: u16) -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "klopf=info,iroh=warn".into()),
        )
        .with_writer(std::io::stderr)
        .init();

    let daemon = Daemon::start(Config {
        data_dir,
        http_port: port,
        network: Network::Public,
        running_dir: klopf::daemon::running::default_dir().ok(),
    })
    .await?;
    println!("Klopf is running.");
    println!("Open the web UI: http://klopf.localhost:{}/", daemon.http_port());
    println!("Press Ctrl-C to stop.");
    tokio::signal::ctrl_c().await?;
    println!("Stopping.");
    daemon.shutdown().await;
    Ok(())
}

async fn status(data_dir: PathBuf, port: u16) -> Result<()> {
    let s = Client::new(&data_dir, port)?.status().await?;
    println!("Device ID  {}", s.device_id);
    match (s.name, s.device_label) {
        (Some(name), Some(label)) => println!("Name       {name} ({label})"),
        (Some(name), None) => println!("Name       {name}"),
        _ => println!("Name       not set yet. Open http://klopf.localhost:{port}/ to finish setup."),
    }
    if s.online {
        println!("Endpoint   online. Others can reach this computer.");
    } else {
        println!("Endpoint   offline. Messages wait in the outbox.");
    }
    Ok(())
}
