# Mali

Mali is a native Rust desktop app for working with a team of AI agents. Pick a teammate, send a task, and follow the conversation. Teammates can consult each other and create files in their own folders. The app is an independent implementation inspired by [Grok Bot](https://grok.com/news/designing-grok-bot).

## Start on Mac

[Download Mali for Apple silicon](https://devbellator.github.io/mali/) or [build from source](#build-and-verify). Unzip the download, move **Mali.app** to Applications, and open it. Connect your provider in **Settings**. Click **New agent**, choose a saved connection, type a name, and press Return to chat. For local chat, start Ollama and install a tool-capable model such as `ollama pull qwen3:4b`.

### Update an existing installation

Open **Settings** at the top of the sidebar or press **⌘,** on Mac. The installed version, **Check for Updates…**, and the automatic update preference appear at the top of Settings in the Mac download. Mali waits for active tasks to finish before restarting for an update.

On 0.7.0, use **Check for Updates…** under Mali’s menu bar icon. On 0.6.1 or earlier, or Quipshell, choose **Quit** from the app menu, install the download once, and open the copy in Applications. Your saved teammates, chats, files, and connection settings carry over.

| Connection | Setup |
| --- | --- |
| ChatGPT | Choose **Sign in with ChatGPT**, allow plan usage in the browser, then select an account and one of its available models. The free local app supports eligible ChatGPT Plus and Pro plans. [Sign in with ChatGPT](https://developers.openai.com/cookbook/articles/sign-in-with-chatgpt) |
| Claude Code | Install Claude Code and choose **Sign in with Claude Code**. Use a Claude account with Claude Code access. Mali runs the official client for each task. [Claude Code setup](https://code.claude.com/docs/en/setup) |
| Grok | Install the Grok CLI. Choose **Sign in with Grok CLI**, complete the provider login, then save. The client uses its own account session. [Grok CLI](https://docs.grok.com/build/cli/headless-scripting) |
| Google Antigravity | Install Antigravity CLI, choose **Sign in with Google Antigravity CLI**, and sign in to a Google account with Antigravity access. [Google’s client guide](https://antigravity.google/docs/cli/acp) |
| Ollama on this device | Start [Ollama](https://ollama.com/download) and choose an installed model below the message box. The starter tag is `qwen3:4b`. |
| Ollama account | Select **Open Ollama to sign in** and sign in to your account. Choose an available cloud model, then **Save connection**. Your Ollama plan’s usage limits apply. [Ollama Cloud](https://docs.ollama.com/cloud) |
| Ollama Cloud API | Paste an [Ollama API key](https://ollama.com/settings/keys), choose a hosted model, then save. |
| xAI API key | Paste a key from the [xAI API Console](https://console.x.ai/) and choose an API model available to your account. Grok chat subscriptions and xAI API usage have separate billing. [xAI account FAQ](https://docs.x.ai/console/faq/accounts) |

ChatGPT credentials stay in macOS Keychain. The other three clients manage their own credentials. Each native task starts in an empty temporary folder. Mali’s tools provide access to the teammate’s files, handoffs and enabled Linux desktop. Grok’s workspace sandbox also permits host file reads and network access. Google uses its locally available sandbox and permission settings. When a client requests approval for an action, Mali shows the request in the app. Each provider sets account eligibility and usage limits.

To switch subscriptions, click the provider name below the message box. Choose a saved account, or select **Connect ChatGPT…** or another provider. In ChatGPT setup, choose your account and model, then **Use in this chat**. Mali remembers the choice for this agent. You can also pick the saved connection when creating another agent. Settings controls the default for new agents. Claude, Grok, Google and Ollama use the current session in their respective clients.

Click **Model** below the message box to choose a model for that agent. ChatGPT lists models available to that account, and local Ollama lists installed models. For other connections, enter an identifier supported by the provider. **Use default** restores the connection’s model, and **Provider default** lets a signed-in CLI choose.

Click **Close**, the window’s **×**, or press **Escape** to leave Settings. A complete connection saves on close. An unfinished selection stays in Settings until you quit Mali, and a pending ChatGPT sign-in can finish in the background. To store a new or replacement API key in macOS Keychain, click **Save connection**. **Remove saved key** deletes the selected provider’s Keychain entry. You can also supply `OLLAMA_API_KEY` or `XAI_API_KEY` in the launch environment. A saved key takes precedence. Tasks send recent chat, agent instructions and any files the agent reads to the selected provider. The first task checks access.

Mali reads saved credentials silently. If macOS blocks a saved ChatGPT account, choose **Unlock saved ChatGPT account**. If your browser sign-in finishes and Keychain still needs approval to store it, choose **Unlock to save ChatGPT sign-in** in the same form. For a blocked API key, choose **Authorize saved credential** in Settings. The “org.quipshell.desktop” entry is Mali’s original Keychain service name. **Always Allow** authorizes future reads by this copy of Mali. Ad-hoc-signed updates can require fresh authorization. Distributors should keep the same bundle identifier and Developer ID signing identity across [releases](#distribute-a-notarized-mac-build). Local Ollama, Claude Code, Grok CLI and Google Antigravity can run without opening Mali’s Keychain item.

## Give a teammate a computer

1. Open [Docker Desktop](https://docs.docker.com/desktop/setup/install/mac-install/) on your Mac.
2. Select your teammate and choose **Computer → Start computer**. The first start builds the Linux desktop image. Each teammate gets a separate screen and home folder.
3. Send a task in chat and open **Computer** to watch. Choose **Take control** to click, type, or open the editor or browser. **Hand back to agent** returns control. If a task ended while waiting for you, ask the teammate to continue.

Each desktop opens Mousepad with `~/Documents/Notebook.txt` and includes the lightweight NetSurf browser. Modern sites that require extensive JavaScript may need a different browser. Tool-capable models can read window titles, launch apps, type and press keys. Visual tasks such as clicking a particular item require a model that supports both screenshots and tools. Viewing the screen yourself works independently of the model.

Save documents before selecting **Stop computer**. Mali retains the teammate’s home in a Docker named volume and reconnects using the desktop identity in the app workspace. Choose **Files** at the top of the chat to open the teammate’s separate chat work folder. Back up the app workspace and the Docker home volumes together to restore both. [Docker volume storage](https://docs.docker.com/engine/storage/volumes/)

The local app must be running and the Mac awake for agents to work. A guest has outbound network access through Docker and can reach services available on that network. Mali mounts only that teammate’s home volume, uses an unprivileged guest account and publishes no desktop ports. Screenshots requested by an agent are sent to its selected model provider. Taking control blocks new agent input and captures until handback. For jobs that continue while the Mac sleeps, see the [always-on server design](CLOUD.md).

## Menu bar and voice

- Closing the Mac window leaves Mali available from its speech-bubble menu bar icon. Pick **Open Mali** to return or **Quit Mali** to exit. Choose **Open at Login** on macOS 13 or later to launch on future sign-ins. macOS may ask you to approve the login item.
- Select your teammate, then use the menu bar item **Listen for “Daddy’s home”**. Grant Microphone and Speech Recognition access. Say **“Daddy’s home”** followed by your command, or pause and give the command within 12 seconds. Pause briefly at the end to submit. **Pause listening** releases the microphone.
- Wake detection and English transcription run on this Mac while it is awake and Mali is running. On-device US English speech recognition and a microphone are required. The app sends the recognized command to the selected teammate and stores it in the conversation. Ambient transcripts stay in memory and Mali does not save recordings. Anyone in microphone range who says the phrase can activate it.
- For replies in your voice, create a **Personal Voice** in **System Settings → Accessibility → Personal Voice** (under **Speech** on newer macOS), record Apple’s prompts, and enable **Allow applications to use your Personal Voice**. Then choose **Use my Personal Voice…** in Mali and grant access. If more than one personal voice is available, choose yours. This requires a supported Apple silicon Mac with macOS 14 or later. **Use system voice** also works without training. In **Settings → Voice → Read replies aloud**, choose **Off**, **Voice commands**, or **All replies**. All replies includes new final answers to typed and spoken tasks and final answers from delegated teammates. Activity, errors and earlier chat entries stay silent. [Apple’s Personal Voice guide](https://support.apple.com/en-us/104993)

### Use your own voice with Pocket TTS

1. Make a short, clean recording of yourself speaking and save it as a 16-bit PCM WAV file on your Mac. Pocket TTS uses this clip as a reference. You can use a new recording by restarting the voice server with a different file.
2. Install `uv`, accept Kyutai’s voice-model terms on Hugging Face, and sign in locally using `uvx hf auth login`. [uv installation](https://docs.astral.sh/uv/getting-started/installation/) · [Kyutai model access](https://huggingface.co/kyutai/pocket-tts)
3. Start the server in Terminal with the command below. Replace the sample path with your recording and leave the process running.

```sh
uvx pocket-tts serve --host 127.0.0.1 --port 7984 --default-voice "$HOME/Music/my-voice.wav"
```

4. Choose **Use local Pocket TTS** from Mali’s menu bar. It uses your reference voice for the replies selected under **Read replies aloud**. Mali sends reply text to the loopback server and plays the returned audio. Your recording stays on your Mac. The first run downloads model weights. [Pocket TTS source](https://github.com/kyutai-labs/pocket-tts) · [Server options](https://kyutai-labs.github.io/pocket-tts/CLI%20Commands/serve/)

## Work with multiple teammates

Create a second teammate, then ask the first to consult it by name. Expand the activity in the conversation to follow the handoff. Open the teammate’s **Files** tab to see what it saved. You can also drop a UTF-8 text file into the teammate’s window. Each teammate handles one task at a time and can consult one available teammate per task.

## Code architecture

| Layer | What runs there |
| --- | --- |
| Desktop | Rust and egui draw the agent roster, chat, Settings and computer viewer. Objective-C connects the Mac menu bar, Keychain, voice and Sparkle updater. [Desktop](src/desktop.rs) · [Mac integrations](native/) |
| Workspace | A shared Rust `Hub` persists profiles, conversations and connection choices in local JSON. Each active agent has a background task and can hand work to a teammate. [Team and storage](src/team.rs) |
| Models and tools | The task loop uses the agent’s saved connection. ChatGPT and HTTP providers call model endpoints. Claude Code, Grok and Google use their installed clients, with access to Mali’s task tools. [Task loop](src/runtime.rs) · [HTTP providers](src/providers.rs) · [Native clients](src/native_agent.rs) |
| Linux computer | The Rust desktop controller starts or reconnects to an agent’s Docker container. The Debian image contains the desktop, editor and browser. [Controller](src/computer.rs) · [Guest image](guest/Dockerfile) |

## Storage

Profiles, chats, model settings and agent files persist in the OS application data directory. Each teammate can list, read and create files up to 64 KiB with the extensions `.md`, `.txt`, `.csv`, `.json`, and `.log`. Agents save revisions under new filenames.

Set `MALI_DATA` to choose another workspace. `MALI_PORT` changes the local Ollama port from 11434. `MALI_MODEL` sets the starting local model for new profiles. Existing profiles keep their saved local model. Mali reopens an existing Quipshell workspace, Keychain entries and Linux homes. The corresponding `QUIPSHELL_*` environment variables still work. One running instance owns each workspace. A forced quit marks unfinished tasks as interrupted on the next launch.

## Build and verify

Install stable Rust and the native build tools for your platform. On macOS, use Xcode or Command Line Tools with a macOS 14 or newer SDK. Build the Mac app bundle with the following command.

```sh
./bundle-macos.sh
```

Open `dist/Mali.app`. The script verifies and embeds the pinned Sparkle framework and writes `dist/Mali-Mac.zip`. By default it signs locally, and Gatekeeper can show the unverified-app warning for a downloaded copy. For a source build without the Mac updater, use `cargo run --release --locked`. The menu bar, wake listening, Keychain and Personal Voice integrations are specific to macOS.

### Distribute a notarized Mac build

Install a **Developer ID Application** certificate and its private key in your Mac’s Keychain using your Apple Developer Program account. Use Xcode’s notarytool to store your Apple notarization credentials locally. The first command prompts for them. Substitute your exact certificate name in the second command. [Apple’s Developer ID guide](https://developer.apple.com/developer-id/)

```sh
xcrun notarytool store-credentials MaliNotary
MALI_SIGN_IDENTITY="Developer ID Application: Your Name (TEAMID)" MALI_NOTARY_PROFILE=MaliNotary ./bundle-macos.sh --notarize
```

The distribution build signs with the hardened runtime and a secure timestamp, waits for Apple’s acceptance, staples the ticket to the app and checks the extracted ZIP with Gatekeeper. The [release notes](https://github.com/devbellator/mali/releases/latest) identify how each download was signed. [Apple’s notarization workflow](https://developer.apple.com/documentation/security/customizing-the-notarization-workflow)

### Publish an in-app update

For each release, raise the Cargo version and the short version and build number in `native/Info.plist`. Build the bundle, then run `./scripts/make-appcast.sh`. This signs the update archive and feed using the Mali publisher’s Ed25519 key in macOS Keychain and verifies both signatures. Publish `dist/Mali-Mac.zip` and `dist/appcast.xml` together in the GitHub release tagged `v<short version>`, then mark it latest. Existing installations trust the public key in their bundle. A fork distributing updates needs its own key and feed URL. [Sparkle publishing guide](https://sparkle-project.org/documentation/publishing/)

### Tests

```sh
cargo test --locked
```

To exercise two real Linux desktops, start Docker and run `cargo test --locked --bin mali desktop_controls_and_persists_in_an_isolated_home -- --ignored`. This checks screenshots, manual takeover, browser launch and independent documents after reopening the workspace.

On macOS the wake gate can be tested independently of microphone permissions.

```sh
clang -fobjc-arc -framework Foundation native/wake.m native/wake_test.m -o /tmp/mali-wake-test
/tmp/mali-wake-test
clang -fobjc-arc -fblocks -framework Foundation -framework AppKit -framework AVFoundation -framework ServiceManagement -framework Speech native/speech_test.m native/wake.m native/pocket.m -o /tmp/mali-speech-test
/tmp/mali-speech-test
```

To verify automatic credential access against a temporary Mac keychain, run these two commands.

```sh
clang -fobjc-arc -fblocks -Wno-deprecated-declarations native/credentials_test.m -framework Foundation -framework Security -o /tmp/mali-credentials-test
/tmp/mali-credentials-test
```

With a local Pocket TTS server running on port 7984 and a Mac with audio output, run `python3 native/test_pocket.py` to check voice playback and cancellation.

For a live integration test, start Ollama with a tool-capable model and use its installed tag.

```sh
MALI_MODEL=qwen3:4b cargo test --locked --bin mali live_agent_delegates_file_creation -- --ignored --nocapture
```

The optional `mali-chat` binary provides the earlier standalone terminal chat. Mali’s source is [MIT licensed](LICENSE). Model weights and hosted services have their own terms.
