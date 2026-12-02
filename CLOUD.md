# Always-on agent computers

The free Mac app runs tasks on the Mac. Choosing **Computer → Start computer** gives that teammate a Debian 12 desktop in local Docker, with its own screen and persistent home volume. Desktop tasks need the Mac awake and Docker running. The hosted version described below is a design proposal.

Grok Bot gives each user a persistent Firecracker microVM. That user's personal Bots share the machine, and delegated coding tasks can run on separate cloud computers. Grok's architecture guide identifies the virtualization technology and leaves the Linux distribution unspecified. [Grok Bot architecture](https://docs.grok.com/grok-bot/teams-and-enterprises#architecture)

## Run a desktop on a private Linux VM

Start with a Linux VM you control, Docker Engine, and disk storage that survives a VM restart. Run these commands over SSH from the Mali source checkout on that VM. This starts one agent’s Debian desktop. The Mac app currently connects only to its local Docker socket. [Install Docker Engine](https://docs.docker.com/engine/install/)

```sh
docker build -t mali-guest:local guest
docker run -d --name mali-robin --restart unless-stopped --init \
  --user 1000:1000 --cap-drop ALL --security-opt no-new-privileges \
  --pids-limit 192 --memory 768m --shm-size 128m \
  --mount type=volume,source=mali-robin-home,target=/home/agent \
  mali-guest:local
docker exec mali-robin qs-desktop ready
docker exec mali-robin qs-desktop screen > robin.png
```

Open `robin.png` to see the desktop. To add a second agent, repeat the run command with a different container name **and** volume name. Stop and resume Robin with `docker stop mali-robin` and `docker start mali-robin`. Back up the named volume independently of the VM. [Docker volume backups](https://docs.docker.com/engine/storage/volumes/#back-up-restore-or-migrate-data-volumes)

## Connect the Mac to a hosted worker

The missing pieces are a service the Mac can sign in to and a task worker on the VM. The first end-to-end milestone is to submit a task from Mali, quit the Mac app, then reopen it and see the completed reply and saved document. Keep the Docker socket private to the worker. Pointing the Mac at a remote Docker context alone would still leave the model and task loop on the Mac.

Start with one private Linux VM for one workspace owner. Reuse the Rust task loop, the guest image and one persistent home volume per teammate. Keep the desktop viewer, microphone, wake phrase and Personal Voice on the Mac. Voice activation requires an awake device with a microphone.

Each teammate would have a separate Linux container, screen and home volume on that VM. The containers would share the host kernel. If each teammate needs its own kernel, provision a VM per teammate, store its VM and disk IDs, and route its worker and viewer there. Stop the VM when idle and reattach its disk on restart.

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
