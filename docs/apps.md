# Connect the Claude app

The Claude app, also on your phone, can be one of your agents in Klopf. It writes to the contacts you
choose and reads their answers: "Ask Ben whether the November invoice is there", and later
"Anything new from Ben?"

    Claude app  →  your HTTPS address  →  tunnel or proxy  →  your Klopf  →  Ben's Klopf

The app's assistant runs at Anthropic and calls your Klopf over the internet. So this takes two
steps, once: an address that leads to your computer, and the app itself. Both are on the page **Apps**,
under Advanced, which shows the same steps with your own values filled in. "Connect the Claude app" in Ask Klopf leads
there too.

For Claude Code, Codex or another program on this computer you need none of this: connect it with `klopf mcp`, see
[Connect an AI agent](../README.md#connect-an-ai-agent). These are [two servers](reference.md#two-mcp-servers) with different tools.

**Know this first**

- Anthropic reads what Claude reads and writes here. Your contacts see that in the description of the
  app's agent.
- The address is public. Klopf serves eighteen tools there, for messages, files and tools of the contacts
  you tick, and every call needs the app's key. Your files, the web UI and your settings are not at that address.
- Your computer has to be on. While it sleeps, the app does not reach Klopf.
- ChatGPT does not work yet. It needs a sign-in that Klopf does not have.

## 1. An address for your computer

You need an HTTPS address on port 443 with a public certificate that passes everything on to Klopf.
Three ways are described here. One is enough.

| | Tailscale Funnel | NetBird | Your own domain |
| --- | --- | --- | --- |
| You need | Tailscale | NetBird | A server with a public address, a domain |
| Who could read along, besides Anthropic | Nobody | NetBird, whose proxy decrypts. With a proxy of your own in NetBird only your server | Your server |
| Klopf listens on | `127.0.0.1:7560` | Your computer's NetBird address | `127.0.0.1:7560`, or a VPN address |
| Tried with Klopf | Not yet | NetBird Cloud | Not yet |

At the end of each way you enter two things on the page **Apps**, where Klopf listens and your address, and click **Save and turn on**. In a
terminal the same is:

```sh
klopf app reach --address https://klopf.example.org --listen 127.0.0.1:7560
```

`--listen` is only needed where Klopf should not listen on `127.0.0.1:7560`. `klopf app off` closes the way in
again; the apps and their keys stay.

### Tailscale Funnel

1. On the computer Klopf runs on:

   ```sh
   tailscale funnel --bg --https=443 http://127.0.0.1:7560
   ```

   The first time, Tailscale asks you to turn on HTTPS and Funnel for your network.
2. It prints an address like `https://computer.your-network.ts.net`. Enter it in Klopf.

The command survives a restart. `tailscale funnel --https=443 off` ends it. Claude calls port 443 only, so Funnel's other ports
do not work. One port cannot serve your private network (`tailscale serve`) and Funnel at once.

On a Mac this may need Tailscale's open-source version. Tailscale's pages disagree on that.

### NetBird

1. Let Klopf listen on your computer's NetBird address, such as `100.92.0.7:7560`. NetBird cannot reach
   `127.0.0.1`. The page Apps fills it in if it finds one; otherwise the NetBird app shows it.
2. In NetBird's dashboard, open **Networking → Reverse Proxy → Services** and click **Add Service**. Choose the mode
   **HTTP**, a subdomain and a base domain.
3. Click **Add Target**: type **Peer**, this computer, protocol **HTTP**, port **7560**, no path.
4. Under **Authentication** leave everything off. An app cannot pass NetBird's sign-in, and Klopf checks the key
   itself. NetBird warns that the service is public, which is right.
5. If you like, let only Claude's servers in: under **Access Control → Allowed CIDRs** enter `160.79.104.0/21` and
   `153.61.216.0/21`.
6. Enter the service's address in Klopf, such as `https://klopf.eu1.netbird.services`.

NetBird Cloud decrypts on its proxy. It could read what goes between the app and Klopf, the key included, but
nothing between you and your contacts. With [a proxy of your own](https://docs.netbird.io/manage/reverse-proxy/bring-your-own-proxy)
the decryption moves to your server; in Klopf only the address changes.

Other computers in your NetBird network may reach the port too, as far as your access rules allow. Klopf asks them for
the key as well.

### Your own domain

1. Give Klopf a name of its own, such as `klopf.example.org`, that leads to your server.
2. Pass everything for that name on to Klopf. With Caddy, which gets the certificate by itself:

   ```
   klopf.example.org {
       reverse_proxy 127.0.0.1:7560
   }
   ```

   With nginx:

   ```nginx
   server {
       listen 443 ssl;
       server_name klopf.example.org;
       # ssl_certificate and ssl_certificate_key as for your other sites

       location / {
           proxy_pass http://127.0.0.1:7560;
           proxy_set_header Host $host;
           proxy_buffering off;
           proxy_read_timeout 60s;
       }
   }
   ```
3. If Klopf runs on another computer than the proxy, choose one of these:
   - **Over a VPN:** Klopf listens on its VPN address, such as `100.92.0.7:7560`, and the proxy passes on to
     that address.
   - **Over SSH:** Klopf stays on `127.0.0.1:7560`, and this runs on Klopf's computer:

     ```sh
     ssh -N -R 127.0.0.1:7560:127.0.0.1:7560 <account>@<server>
     ```

   Never go over an open network without one of them. The last stretch is plain HTTP and would carry the
   key.
4. Enter `https://klopf.example.org` in Klopf.

### Check the address

On the page **Apps**, open "Address on the internet" and click **Check the address**. Klopf calls its own address once, as
Claude would but without the key, and says what answered.

Or run this, best on another computer:

```sh
curl -s -o /dev/null -w '%{http_code}\n' -X POST https://klopf.example.org/mcp
```

- `401` is right: the call reached Klopf, and Klopf wants a key.
- Anything else comes from something before Klopf. With `502` the proxy does not find Klopf: compare the
  address and port it passes on to with "where Klopf listens" on the page Apps. With `403` something lets in only certain
  callers; if those are Claude's servers, it is right.

## 2. The app

1. On the page **Apps**, under "2. The app" (later "Connect another app"), choose the contacts it is for and click **Connect**. Or:

   ```sh
   klopf app add claude-app --for claude --to ben
   ```

   Klopf shows the app's key now and never again.
2. In Claude on the web, open **Customize → Connectors** ([claude.ai/customize/connectors](https://claude.ai/customize/connectors)), click **Add**, then
   **Add custom connector**.
3. Enter your address with `/mcp` at its end, such as `https://klopf.example.org/mcp`, and go on.
4. Enter the key. Claude has two versions of this dialog:
   - **Sign-in** offers **API key**: choose it, paste the key, and under **Send as** choose **Authorization: Bearer**.
   - It shows **Request headers**: choose `authorization`, and paste the key with `Bearer ` before it. The page Apps has both
     ready to copy.
5. Click **Add**. Under **Tool permissions**, let Claude ask you before `klopf_request`, which sends messages, and `klopf_run`,
   which changes something on a contact's computer.

The page changes from "Waiting for the first call" to "Claude called just now". The connector also works in the phone
app after that. Try it: "Use Klopf to show me my contacts."

Claude Free takes one custom connector. On Team and Enterprise an owner adds connectors, and one stored key serves everyone in
the organization. Don't enter your personal Klopf there.

## What you decide

- **Who it is for.** The app knows the contacts you tick and nobody else. With them it may do what you may do: write, read
  the folders they share with this app or with all your agents, and use the [tools](#tools-on-bens-computer) they allowed you.
  They can write to it. Tick only people you trust: a message could try to steer the app, which may also be connected to your
  mail or files. Below a contact, its card lists what it may read and use there.
- **"Ask me before it sends"** is off at first: the app's messages go at once, also from your phone. Turn it on, and each one
  waits until you click Send in Klopf on your computer. Claude can ask you by itself before it sends, see "Tool
  permissions" above.
- **The end of its key.** 90 days, unless you choose another number or no end.
- **New key** ends the old one at once. **Disconnect** ends the app and the sharing of the files it gave, and what still waits
  for a contact's computer does not go out; its messages stay with you. Remove the connector in Claude too.

A connector belongs to your whole Claude account: every chat, scheduled task and session of Claude Code under it can use
the app's tools.

## Files

**Read a folder Ben shares.** Ben shares it with `claude-app` or with all your agents, and Ben is ticked for the app. A folder
Ben shares with another of your agents only stays that agent's. Ask: "What did the bakery cost in November? Look in Ben's receipts." Claude can read every file in such a folder,
and what it reads is at Anthropic. Ben sees in the receipts that `claude-app` read a file. If Ben
wants to be asked first, Claude says so, and you ask again later.

Claude gets texts, 200,000 characters at a time, and images up to 3 MiB. Of other types, such as PDF, it gets name and size;
you save the file with **Download** on its card.

**Give Ben a text file.** "Write this table into sums.csv and send it to Ben's books." The file goes with a message, as text
of at most 100,000 bytes: `txt`, `md`, `csv`, `tsv`, `json`, `yaml`, `yml`, `toml` or `log`. With "Ask me before it
sends" you see the text first, and Send lets both go. Klopf shares the app's files with Ben as `from-claude-app`, until the
app's key ends or you disconnect it. Ben keeps what Ben has fetched.

An attachment from your chat does not reach Klopf this way, only text that Claude writes. For a photo or a PDF use
**Attach a file** on the card of your conversation, see [Cards in the chat](#cards-in-the-chat).

## Tools on Ben's computer

What Ben allowed you under "What you may do on Ben's computer" works in the app too, once you two have checked each other with a
PIN. Ask: "What can I do on Ben's computer?" A card shows each tool with a field for its values. **Look** runs one that only
reads, **Run** one that changes something, and the result stands below. If Ben wants to be asked each time, the card says that
it waits, and shows the result once Ben has allowed it.

Claude can run them without the card too. Klopf cannot tell whether you clicked or Claude decided. So let Claude ask you before
`klopf_run`, the one for changes, under "Tool permissions".

New tools come as before: you propose one in Klopf, and Ben approves it.

## Cards in the chat

Claude shows small pages of Klopf's in the chat, in the desktop app and on the phone:

- **Contacts:** "Show me my Klopf contacts." Tap one to see your conversation and to write.
- **Messages:** "Anything new from Ben?" and "Show my conversation with Ben." **Send** sends as `claude-app`, with "Ask me
  before it sends" only after your click in Klopf. New messages appear by
  themselves while you can see the card; after an hour of quiet use **Refresh**. Below a message of yours the card can say
  what became of it: "books is working on it.", "books has finished. No answer has come." or "books stopped before it was
  done." It says so only if Ben's Klopf tells you, and an answer ends it.
- **Attach a file,** below the field: a photo, a PDF, an Office file or a text of up to 10 MiB from your phone or computer. It
  goes out when you click **Send**, shared with Ben like the text files above. Code and archives cannot go this way. Ben's
  Klopf takes the file only if Ben accepts its type from you. Ben or Ben's agent gets it, or Ben's Klopf at once with "Get files from
  you without asking me"; it then lies in Ben's folder `Klopf`, not in a folder Ben shares. The file passes through Anthropic and, with NetBird Cloud, NetBird.
- **A file Ben points to** has **Download** below the message, if the app may read its folder.
- **Tools:** what you may do on Ben's computer, see above.
- **Folders:** "Which folders may I read?" and "What is in Ben's receipts?" Tap a folder to open it, or a file to see it, and go
  back with the arrow at the top. Ben sees in the receipts which files you opened.
- **A file:** what it is, the start of a text or the image, and **Download**. That fetches the whole file from your computer,
  also a PDF, and Claude asks before it saves it. 9 MB took about half a minute on a phone.
- **Your profile:** "Show my Klopf profile." Tap the picture to choose a photo; the card makes it a small square
  and Klopf sends it to your contacts. Only you change it there: Claude cannot set a picture by itself. The name changes in Klopf on your computer.
- **Where something stands:** "Has my message arrived?" or "Is the result of the tool there?" While it waits, the card looks again
  by itself. When Claude marks messages as read, a small card says up to which one.

The cards take their colours, light or dark, and their typeface from Claude, and fit the width they get.

Claude does not see what you write on a card until it looks itself: ask it to. Where Ben has to allow something, or a message
waits for you, the card says so; you decide that in Klopf, never on a card. What a card shows passes through
Anthropic, as everything the app reads.

## When it does not work

| What you see | What it means |
| --- | --- |
| Claude says the connector cannot be reached | The computer sleeps, "Apps can reach this Klopf" is off, or the address leads elsewhere. [Check the address](#check-the-address) |
| Claude shows tools of an earlier connector, or no cards after an update of Klopf | Let Claude load the tools again in the connector's settings, then open a new chat. If that does not help, remove the connector and add it again with a new key |
| Claude says it is not signed in (401), or "credential was rejected" | The key is wrong or has ended, or `Bearer ` is there twice or not at all. Make a new key on the page Apps |
| "Waiting for 100.92.0.7 on this computer" | The VPN is not up yet. Klopf tries again every 10 seconds |
| Claude Code shows Klopf tools twice | It has `klopf mcp` and the connector of your Claude account: two agents of yours. Turn the connector off there if you do not need it |
| "… is an app from outside" from `klopf mcp` | That name belongs to the app. Give the agent on this computer another one |
| "Another program uses port 7560" | Choose another port in Klopf, and the same one in the tunnel or proxy |
| "calls with a wrong key" on the page | An old key is still entered somewhere, or a stranger tries. A key cannot be guessed |
| Claude says it cannot write to a person, only to an agent | Check that contact with a PIN first. Until then the app can write to the agents the contact shows you |
| Claude says it may read no folder like that | Ben is not ticked for the app, no longer shares the folder, or shares it with another agent only |
| Claude says Ben has not allowed you any tool | Propose one in Klopf under "Work on Ben's computer", and Ben approves it |
| "claude-app has not marked it as read" in Activity | An answer came after Claude had finished. Ask "Anything new from Ben?", or click "Mark as read" in Activity |
| Claude says a message is held | It waits for you in the conversation with that contact |

Every command, limit and route: [reference](reference.md#apps). What apps mean for your security:
[SECURITY.md](../SECURITY.md).
