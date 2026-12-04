# The official web client's side of the call harness: agent-browser and its
# Chrome for Testing, with the libraries a headless Chrome needs.
FROM node:22-bookworm
RUN npm install -g agent-browser && agent-browser install --with-deps \
 && apt-get install -y --no-install-recommends python3 python3-websockets jq ca-certificates espeak-ng \
 && rm -rf /var/lib/apt/lists/*
# What a browser's fake microphone says, over and over: speech, since a
# group call's server forwards nobody who is silent and the client's noise
# removal takes a tone for noise. (Chrome's own fake microphone reached our
# client in a one to one call as a few packets a second and in a group call
# as none.)
RUN espeak-ng -s 150 -w /opt/voice.wav "This is the call harness speaking. One, two, three, four, five, six, seven, eight, nine, ten. The quick brown fox jumps over the lazy dog, and keeps on talking so that there is always a voice to hear."
WORKDIR /harness
