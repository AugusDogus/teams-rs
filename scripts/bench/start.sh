#!/bin/bash
# Run inside a private lab directory. Never mount the source profiles.
set -euo pipefail
umask 077
n=$1
client=${n##*-}
mkdir "$n"
mkdir "$n"/{home,data,run,cache,config}
printf 'pcm.!default { type null }\npcm.null { type null }\n' > "$n/asound.conf"
case "$client" in
web|sender)
    account=coderabbit
    if [ "$client" = sender ]; then account=ask; fi
    cp -a --reflink=auto "$STATE/profiles/$account" "$n/profile"
    for f in "$n"/profile/Singleton{Lock,Socket,Cookie}; do if [[ -L "$f" ]]; then unlink "$f"; fi; done;;
tfl)
    mkdir -p "$n/profile/Partitions"
    cp -a --reflink=auto "$STATE/profiles/coderabbit/Default" "$n/profile/Partitions/teams-4-linux";;
rs)
    cp web/group "$n/"
    cp -a web/native/coderabbit/config/teams-client "$n/config/";;
*) exit 1;;
esac
gpu_args=(--device=/dev/dri/renderD128:/dev/dri/renderD128:rw)
if [[ ${BENCH_GPU:-nvidia} = nvidia ]]; then
    gpu_args=(
        --gpus all
        --device=/dev/dri:/dev/dri
        -e NVIDIA_DRIVER_CAPABILITIES=all
        -e __GLX_VENDOR_LIBRARY_NAME=nvidia
        -v /usr/share/glvnd/egl_vendor.d/10_nvidia.json:/usr/share/glvnd/egl_vendor.d/10_nvidia.json:ro
        -v /usr/share/vulkan/icd.d/nvidia_icd.json:/usr/share/vulkan/icd.d/nvidia_icd.json:ro
        -v /usr/share/egl/egl_external_platform.d:/usr/share/egl/egl_external_platform.d:ro
        -v /usr/lib/x86_64-linux-gnu/libnvidia-egl-gbm.so.1:/usr/lib/x86_64-linux-gnu/libnvidia-egl-gbm.so.1:ro
        -v /usr/lib/x86_64-linux-gnu/libnvidia-egl-wayland.so.1:/usr/lib/x86_64-linux-gnu/libnvidia-egl-wayland.so.1:ro
        -v /usr/lib/x86_64-linux-gnu/gbm:/usr/lib/x86_64-linux-gnu/gbm:ro
    )
fi
docker run --rm -d --name "$T-$n" --label "teams.bench=$PWD" --shm-size=2g "${gpu_args[@]}" \
    -v "$PWD/$n:/bench" -v "$PWD/scripts:/scripts:ro" -v "$PWD/tools:/tools:ro" -v "$APP:/app:ro" \
    -v "$PWD/teams-for-linux:/opt/teams-for-linux:ro" -v "$PWD/chrome:/browser:ro" \
    -e CLIENT="$client" -e DISPLAY=:87 -e HOME=/bench/home -e XDG_CACHE_HOME=/bench/cache \
    -e XDG_DATA_HOME=/bench/data -e XDG_CONFIG_HOME=/bench/config -e XDG_RUNTIME_DIR=/bench/run \
    -e ALSA_CONFIG_PATH=/bench/asound.conf -e E2E_USER_DATA_DIR=/bench/profile \
    -e BENCH_GL_PATTERN="${BENCH_GL_PATTERN:-OpenGL renderer.*NVIDIA L4}" \
    -e TEAMS_NO_PERSIST=1 -e TEAMS_OBSERVER=1 -e TEAMS_NO_NOTIFY=1 \
    "$IMG" bash /scripts/display.sh >/dev/null
for _ in {1..100}; do if test -f "$n/ready"; then break; fi; sleep .2; done
test -f "$n/ready"
if [[ $n = v-* ]]; then
    cp "$STATE/meeting.link" "$n/"
    printf 'pcm.!default { type pulse }\nctl.!default { type pulse }\n' >"$n/asound.conf"
    docker exec -d "$T-$n" bash /scripts/pulse.sh
    sleep 1
    docker exec "$T-$n" bash -ec 'pactl set-default-sink speaker; pactl set-default-source mic.monitor'
    if [ "$client" = sender ]; then
        docker exec "$T-$n" ffmpeg -loglevel error -f lavfi -i 'testsrc2=size=640x360:rate=20:duration=6' -pix_fmt yuv420p /bench/pattern.y4m
    fi
fi
docker exec -d "$T-$n" bash /scripts/launch.sh
