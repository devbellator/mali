# Always-on agent computers

Mali 0.5 runs the agents and their Linux desktops on the Mac. This design moves **both the agent task and its Linux desktop** to a server so the Mac can disconnect after submitting a task.

## How Grok Bot assigns computers

xAI describes one persistent Firecracker microVM per user. Your personal Bots share its files, browser sessions and accounts. A Team Bot uses its own computer in shared conversations such as Slack channels and group chats. In a private chat it usually uses the member’s computer. Grok Bot can also delegate coding tasks to Cloud Agents that run on separate computers. [Grok Bot team architecture](https://docs.x.ai/grok-bot/teams-and-enterprises)

## First hosted version

Start with one private Linux VM for one workspace owner. Reuse the Rust task loop, the guest image and one persistent home volume per teammate. Keep the desktop viewer, microphone, wake phrase and Personal Voice on the Mac. The server can finish accepted tasks while the Mac sleeps. Voice activation requires an awake device with a microphone.

For example, Robin and Finch would each have a separate Linux container, screen and home disk on that VM. The containers share the host kernel. If each agent needs its own kernel and credentials, have the service provision a VM per teammate from the same desktop image, store its VM and disk IDs with the teammate, and route the worker and viewer to that VM. Stop the VM when idle and reattach its disk on restart. A managed VM per teammate can provide this isolation without operating Firecracker directly.

| Component | Responsibility |
| --- | --- |
| Mac app | Sign in, submit tasks with a unique request ID, show progress, watch the selected desktop and request manual control. Reconnect with the last acknowledged event number. |
| Rust service | Authenticate each request, check workspace membership and resolve the teammate’s computer on the server. Keep Docker access private on the VM. Serve screen frames and input through an authenticated TLS connection. |
| Task worker | Claim a durable task, run the model loop, checkpoint progress, serialize work per teammate, and publish updates. Handle teammate consultation on the server. |
| Storage | Persist chat, task state and ordered events transactionally in SQLite on the VM’s persistent disk for the single-host pilot. Keep each desktop home on that disk. Snapshot and restore the database and volumes together. |
| Model connection | Run Ollama on suitable server hardware or call a hosted provider from the worker. A local Mac model goes offline with the Mac. Connect the hosted credential explicitly, encrypt it at rest and keep it outside the Linux desktops. |

## From a task to a result

1. **Submit.** The server records the user’s request and returns its task ID. A repeat submission with the same request ID returns the existing task. The Mac can now disconnect.
2. **Work.** The worker claims a renewable lease for that teammate. It records each requested tool action before dispatch and its outcome afterward. After a crash, check the last visible state. Pause for review when an already-dispatched action has an unknown outcome and replay could duplicate it.
3. **Watch or take over.** The server authenticates the viewer, finishes the current input operation and grants exclusive manual control. Pause new agent screenshots and input. If the viewer disconnects during manual control, expire the input token and keep the task paused for explicit handback.
4. **Return.** On reconnect the Mac fetches missed events and a fresh frame. It can show the completed reply or hand an unfinished desktop back to the worker. The agent observes the current screen before resuming.
5. **Idle.** Stop idle desktops to free memory and retain their volumes. Keep the task service reachable while jobs are queued. Apply a per-workspace storage quota and model-spend limit.

## Delivery order and acceptance

| Milestone | Acceptance check |
| --- | --- |
| One private server | Connect a Mac, submit a task, close Mali, and verify an independent client sees the worker finish and the saved document. |
| Recovery and takeover | Disconnect mid-takeover, reconnect, resume, and confirm only one party can send input. Restart the worker mid-action and verify an uncertain action requires review. |
| Backup | Restore a snapshot to a fresh VM and reopen both teammates’ notebooks and task histories. |
| Multiple customers | Put separate customers in separate VM isolation boundaries, bind screen and file access to owner and teammate, restrict guest access to private services and cloud metadata, and test cross-account access and resource limits before opening enrollment. |

This design assumes a single-owner pilot. Provider, region, machine size and budget are deployment choices. A rented server would introduce ongoing compute, disk and model costs.
