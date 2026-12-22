ObjC.import("Foundation");
const input = $.NSFileHandle.fileHandleWithStandardInput;
const ACTIONS = {
  toggle: () => "video.paused ? video.play() : video.pause();",
  seek: (value) => `video.currentTime = ${value};`,
  volume: (value) => `video.muted = false; video.volume = ${value};`,
  muted: (value) => `video.muted = ${value};`,
  speed: (value) => `video.playbackRate = ${value};`,
  picture: () => `
    const inside = video.webkitPresentationMode === "picture-in-picture";
    video.webkitSetPresentationMode(inside ? "inline" : "picture-in-picture");`,
  fullscreen: () => `
    if (document.fullscreenElement) document.exitFullscreen();
    else if (video.webkitDisplayingFullscreen) video.webkitExitFullscreen();
    else video.requestFullscreen ? video.requestFullscreen() : video.webkitEnterFullscreen();`,
};

function execute(command) {
  const app = browser();
  if (!app) return;
  if (command.action === "show") {
    const window = app.windows.byId(command.tab.window);
    window.currentTab = window.tabs[command.tab.index - 1];
    window.index = 1;
    app.activate();
    return;
  }
  const body = ACTIONS[command.action](JSON.stringify(command.value));
  app.doJavaScript(`(() => { ${FIND} if (video) { ${body} } return ""; })()`, { in: findTab(app, command.tab) });
}

let pending = "";
while (true) {
  const data = input.availableData;
  if (Number(data.length) === 0) break;
  pending += ObjC.unwrap($.NSString.alloc.initWithDataEncoding(data, 4)) || "";
  const lines = pending.split("\n");
  pending = lines.pop();
  const commands = lines.filter(Boolean).map((line) => JSON.parse(line));
  commands.forEach((command, position) => {
    const next = commands[position + 1];
    if (command.action === "volume" && next && next.action === "volume") return;
    try {
      execute(command);
    } catch (error) {}
  });
}
