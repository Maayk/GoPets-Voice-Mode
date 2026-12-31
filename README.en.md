<p align="center">
  <img src="assets/gopets-256.png" alt="Geodo, the crystal pet" width="128">
</p>

<h1 align="center">GoPets Voice Mode</h1>

<p align="center">
  Talk to your OpenCode agent while it works.<br>
  A Windows desktop pet, an OpenCode plugin and a built-in MCP server.
</p>

<p align="center">
  <a href="README.md">Português</a> ·
  <a href="#build-and-run">Quick start</a> ·
  <a href="docs/setup.md">OpenCode and MCP</a> ·
  <a href="docs/voice.md">Voice and privacy</a> ·
  <a href="docs/development.md">Development</a>
</p>

I like using [Claude’s voice mode](https://support.claude.com/en/articles/11101966-use-voice-mode). When I started working in OpenCode, I missed being able to talk to my agent while it was editing code. I built GoPets so I could do that in OpenCode too.

Geodo is the little crystal pet in the corner of the screen. It shows what the agent is doing and lets you know when a test fails or a command needs your approval. During a call you can ask what went wrong, interrupt the reply or queue a follow-up.

Gemini Live handles the conversation. The agent in your selected OpenCode Dev (Rune) session works on the project. The menus, voice prompts and setup guides are in Brazilian Portuguese.

## What you need

| Feature | Requirements |
| --- | --- |
| Desktop pet, reminders and focus timer | Windows x64 |
| OpenCode activity and permission requests | OpenCode, Node.js and npm for the plugin |
| Voice calls | OpenCode Dev (Rune), a microphone, a Gemini API key and either Python 3.11+ or uv |
| Claude Code activity | Optional local hooks. Voice control is only available with OpenCode. |

## Build and run

Start in the repository root on Windows with a current Rust toolchain, the MSVC build tools, the Windows SDK and Python 3.11 or newer.

```powershell
cargo build --release --locked
python tools/package.py
```

Open the versioned folder in `dist`. Run `gopets.exe` there to try the pet, or run `install.cmd` for a per-user installation. The package includes the pet artwork and the voice bridge. A copy of the executable on its own is missing those files.

The installer creates shortcuts, copies the app to `%LOCALAPPDATA%\Programs\GoPets` and sets up the voice environment if Python or uv is available. It also copies the OpenCode plugin when it finds your OpenCode configuration. Check the [setup guide](docs/setup.md) for plugin registration and optional MCP integration.

Drag Geodo to move it. Click once to pet it, double-click to bring your agent window forward, or right-click for the menu.

## Start a voice call

1. Open a project and a chat in OpenCode Dev.
2. Right-click Geodo and choose **Configurações de Voz...** (Voice settings). Enter your [Google AI Studio key](https://aistudio.google.com/apikey), pick a voice and save.
3. Choose **Ligar chamada de voz** (Start voice call). Check the chat name before asking the agent to make changes.

The microphone stays open during a call by default. You can interrupt a reply by speaking. For a shared room, the settings also offer push-to-talk with F8 and local name detection with Vosk.

Here are three things to try during a build.

| Say | What happens |
| --- | --- |
| “Como está o teste?” | Geodo checks what the agent is doing. |
| “Por que esse teste falhou?” | A project question can go to the active OpenCode model without replacing the running task. |
| “Quando terminar, atualiza a documentação.” | The follow-up goes into the queue. You can withdraw it before the agent picks it up. |

## How it fits together

| Component | Role |
| --- | --- |
| **Desktop app** · Rust and Win32 | Draws Geodo, the call controls and permission cards. The app only offers approval when it can display the full request. |
| **OpenCode plugin** · JavaScript | Turns tool events into activity updates. Repeated actions share one counter. |
| **MCP server** · stdio | Runs as `gopets.exe mcp`. An agent can check status, change the animation, show a speech bubble or send a spoken update. |
| **Voice bridge** · Python | Streams audio to Gemini Live, follows the selected Rune session and delivers results during a pause in the conversation. |

The plugin and MCP server can run independently. Use the plugin for automatic reactions and MCP when the agent needs to say something specific. Both communicate with the desktop app over local UDP.

## Privacy and costs

The desktop pet works without a Gemini key. During a voice call Gemini receives microphone audio and text context, which can include project details and chat history. GoPets does not capture your screen or save microphone recordings. It does keep recent conversation text on disk.

Gemini and your selected OpenCode provider may charge for usage. Personal searches default to models that OpenCode lists as free. Project questions use the active session’s model. See [voice settings and data storage](docs/voice.md) before using GoPets with private code.

## More

- [Installation and integrations](docs/setup.md)
- [Voice controls, memory and troubleshooting](docs/voice.md)
- [Command line, tests and custom pets](docs/development.md)

## License

[MIT](LICENSE)
