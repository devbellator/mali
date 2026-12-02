FROM debian:bookworm-slim
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    ca-certificates dbus-x11 fonts-dejavu-core mousepad netsurf-gtk openbox scrot tint2 x11-utils xdotool xvfb \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --create-home --uid 1000 agent \
    && install -d -o agent -g agent /home/agent/Documents
COPY --chmod=755 session /usr/local/bin/qs-session
COPY --chmod=755 desktop /usr/local/bin/qs-desktop
USER agent
WORKDIR /home/agent
ENV DISPLAY=:1 HOME=/home/agent LANG=C.UTF-8
CMD ["dbus-run-session", "--", "qs-session"]
