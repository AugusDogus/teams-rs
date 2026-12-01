# The official web client's side of the call harness: agent-browser and its
# Chrome for Testing, with the libraries a headless Chrome needs.
FROM node:22-bookworm
RUN npm install -g agent-browser && agent-browser install --with-deps \
 && apt-get install -y --no-install-recommends python3 python3-websockets jq ca-certificates \
 && rm -rf /var/lib/apt/lists/*
WORKDIR /harness
