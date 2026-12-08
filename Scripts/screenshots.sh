#!/bin/zsh
# Regenerates Calcium's screenshots, light and dark, on the iPhone, the iPad
# and the Mac.
#
#   Scripts/screenshots.sh [-o <folder>] [--no-build] [--install] [iphone] [ipad] [macos]
#
# Each run builds the app and captures every shot below in both appearances.
# Every shot is of the same document, examples/showcase.calcium with its
# prose unwrapped, opened as "Calcium Demo", so two runs give the same pictures; the Prefs shots show
# the preferences over it on iOS, and the Settings window alone on the Mac.
# apps/Calcium/Sources/ScreenshotMode.swift explains the launch arguments.
# With --install the images go into docs/screenshots/ as AVIF, where
# README.md (Calcium's web page) shows them. Scripts/screenshots/kit.sh has
# the rest: the options, where files go, and what the Mac shots need.
# `make screenshots` runs it with --install.
#
# Every shot the page has is made here; none is kept by hand.
set -euo pipefail
cd "${0:A:h}/.."

APP=Calcium
PLATFORMS=(iphone ipad macos)
source Scripts/screenshots/kit.sh
kit_start "$@"

APPEARANCES=(light dark)
BUNDLE_ID=com.twarge.calcium
DERIVED=build/ScreenshotsDerivedData
IPHONE="iPhone 17 Pro"                    # 1206x2622, the App Store's 6.3-inch size
IPAD="iPad Pro 13-inch (M5)"              # 2064x2752, the App Store's 13-inch size
DEMO_SOURCE=examples/showcase.calcium
DEMO="Calcium Demo.calcium"
MAC_WINDOW=640x800
# The day an iPad's status bar shows beside 9:41. simctl takes only this
# spelling: fractional seconds, and the zone with a colon.
STATUS_DATE=$(date -j -f %Y-%m-%dT%H:%M:%S 2026-01-13T09:41:00 +%Y-%m-%dT%H:%M:%S.000%z \
    | sed -E 's/([0-9]{2})$/:\1/')

# shot name : whether the preferences are open. An empty name is the main
# shot. The names are the ones README.md shows.
SIM_SHOTS=(":NO" "Prefs:YES")

# The arguments every launch shares; ScreenshotMode.swift has the rest.
COMMON=(-ScreenshotMode YES)

# demo <file>: writes the demo document, with each paragraph of prose on one
# line. The showcase breaks two of its sentences by hand for a wide editor,
# which reads as ragged on a phone; the app wraps a long line by itself.
# Written afresh, not over the old file, whose extended attributes would
# keep the caret and zoom the app saved on it last time.
demo() {
    mkdir -p "${1:h}"
    rm -f "$1"
    awk '
        /^[^[:space:]#]/ { buffer = prose ? buffer " " $0 : $0; prose = 1; next }
        { if (prose) print buffer; prose = 0; print }
        END { if (prose) print buffer }' $DEMO_SOURCE > "$1"
}

if kit_wants iphone || kit_wants ipad; then
    if (( KIT_BUILD )); then
        kit_step "Building for the iOS Simulator"
        xcodebuild -project apps/Calcium.xcodeproj -scheme Calcium -configuration Debug \
            -destination 'generic/platform=iOS Simulator' -derivedDataPath $DERIVED -quiet build
    fi
fi

sim_capture() { xcrun simctl io $KIT_UDID screenshot --type=png "$1" >/dev/null 2>&1; }

# sim_shots <device type> <platform name>: every SIM_SHOTS shot on that
# device, in both appearances. Each launch starts as a first launch does:
# iOS would otherwise reopen the last document itself. The app opens a fresh
# copy of the demo from its temporary folder, as though it had been picked in
# the launch screen's browser, and notes in tmp/ when the document is on
# screen; the capture waits for that note, since the launch screen stands
# blank for a while first, which looks settled.
sim_shots() {
    local type=$1 platform=$2 udid data ready look entry name prefs out attempt waited
    kit_step "Preparing $APP Screenshots ($type)"
    udid=$(kit_sim "$type")
    xcrun simctl status_bar $udid override --time "$STATUS_DATE"
    kit_sim_install $udid $DERIVED/Build/Products/Debug-iphonesimulator/Calcium.app
    data=$(kit_sim_data $udid $BUNDLE_ID)
    ready=$data/tmp/ScreenshotReady
    mkdir -p "$data/tmp"
    for look in $APPEARANCES; do
        # Switched with the app closed, and given time to finish redrawing:
        # an app launched straight after the switch can stay black.
        xcrun simctl terminate $udid $BUNDLE_ID 2>/dev/null || true
        kit_sim_appearance $udid $look
        sleep 3
        for entry in $SIM_SHOTS; do
            IFS=: read -r name prefs <<< "$entry"
            out=$(kit_name $platform "$name" $look)
            for attempt in 1 2 3; do
                kit_step "$platform $look ${name:-main}"
                xcrun simctl terminate $udid $BUNDLE_ID 2>/dev/null || true
                rm -rf "$data/Library/Saved Application State" "$ready"
                demo "$data/tmp/$DEMO"
                xcrun simctl launch $udid $BUNDLE_ID $COMMON -ScreenshotDocument "$DEMO" \
                    -ShowPreferences $prefs >/dev/null || kit_fail "could not launch $BUNDLE_ID"
                for waited in {1..240}; do
                    [[ -f $ready ]] && break
                    sleep 0.5
                done
                if [[ -f $ready ]]; then
                    KIT_UDID=$udid
                    KIT_SETTLE_DELAY=3 kit_settle "$KIT_OUT/capture/$out" sim_capture
                    kit_frame "$KIT_OUT/capture/$out" "$type" "$KIT_OUT/web/$out"
                    break
                fi
                (( attempt < 3 )) || kit_fail "the demo never opened on the $platform"
                kit_warn "the demo had not opened on the $platform after two minutes; trying again"
            done
        done
    done
    xcrun simctl terminate $udid $BUNDLE_ID 2>/dev/null || true
    kit_sim_appearance $udid light
    xcrun simctl shutdown $udid 2>/dev/null || true
}

kit_wants iphone && sim_shots "$IPHONE" iPhone
kit_wants ipad && sim_shots "$IPAD" iPad

if kit_wants macos; then
    if (( KIT_BUILD )); then
        kit_step "Building for macOS"
        xcodebuild -project apps/Calcium.xcodeproj -scheme Calcium -configuration Debug \
            -destination 'platform=macOS,arch=arm64' -derivedDataPath $DERIVED CODE_SIGNING_ALLOWED=NO -quiet build
    fi
    app=$(kit_mac_copy $DERIVED/Build/Products/Debug/Calcium.app $BUNDLE_ID.screenshots)

    # The Mac's turn, taken here rather than by kit_mac_lock: in KIT_VERSION=1
    # that lock lets go the moment it is taken, since zsh runs an EXIT trap set
    # inside a function when the function returns. Taken at the top level it
    # holds until this script ends. Other apps' runs carry the same kit, so
    # also wait while another app's screenshot copy is running.
    waited=0
    while true; do
        if lsappinfo info -only name "$(lsappinfo front)" | grep -q loginwindow; then
            kit_fail "the Mac is locked: the Mac shots need it unlocked"
        fi
        others=$(pgrep -fl '/build/screenshots-work/[^/]*\.app/Contents/MacOS/' | grep -v -F "$app/" || true)
        if [[ -z $others ]] && mkdir "$KIT_LOCK" 2>/dev/null; then
            break
        fi
        holder=$(cat "$KIT_LOCK/pid" 2>/dev/null || true)
        if [[ -n $holder ]] && ! kill -0 $holder 2>/dev/null; then
            rm -rf "$KIT_LOCK"
            continue
        fi
        (( waited++ == 0 )) && kit_step "Waiting for another app's screenshots to finish with the Mac"
        sleep 5
    done
    print $$ > "$KIT_LOCK/pid"
    KIT_HAS_LOCK=1
    trap 'rm -rf "$KIT_LOCK"' EXIT INT TERM

    for look in $APPEARANCES; do
        # A fresh copy each time: the app keeps its caret and zoom on the file.
        # Its extension is hidden, as a save panel leaves it, so the window is
        # titled "Calcium Demo".
        demo "$KIT_WORK/demo/$DEMO"
        SetFile -a E "$KIT_WORK/demo/$DEMO"
        kit_step "macOS $look main"
        kit_mac_shot "$app" "$(kit_name macOS "" $look)" --open "$KIT_WORK/demo/$DEMO" -- \
            $COMMON -ScreenshotAppearance $look -ScreenshotWindow $MAC_WINDOW -hideTitleBar NO
        # The page calls the Settings window Calcium-Preferences, with no
        # platform. Handed no document, the app would start with the Open
        # panel; this makes it an untitled document, which screenshot mode
        # hides behind the Settings window it opens.
        kit_step "macOS $look preferences"
        kit_mac_shot "$app" "$(kit_name Preferences "" $look)" -- \
            $COMMON -ScreenshotAppearance $look -ShowPreferences YES \
            -NSShowAppCentricOpenPanelInsteadOfUntitledFile NO
    done
    # The copy claims .calcium files, as Calcium does: take it out of Launch
    # Services so that Finder never offers it for them.
    /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister \
        -u "$app" 2>/dev/null || true
fi

kit_finish
