ObjC.import("Foundation");
$.NSBundle.bundleWithPath("/System/Library/PrivateFrameworks/MediaRemote.framework").load;
ObjC.bindFunction("objc_msgSend", ["void", ["id", "selector", "id", "id"]]);
const Request = $.NSClassFromString("MRNowPlayingRequest");
const output = $.NSFileHandle.fileHandleWithStandardOutput;
const mainQueue = $.NSOperationQueue.mainQueue.underlyingQueue;
const prefix = "kMRMediaRemoteNowPlayingInfo";
let requested = null;

function emit(message) {
  output.writeData($(JSON.stringify(message) + "\n").dataUsingEncoding(4));
}

function field(info, name) {
  const value = info.valueForKey(prefix + name);
  return value.isNil() ? null : ObjC.unwrap(value);
}

function requestArtwork(path, key) {
  const request = Request.alloc.initWithPlayerPath(path);
  const completion = ObjC.block(["void", ["id", "id"]], (artwork) => {
    if (key !== requested) return;
    const data = artwork.isNil() ? null : artwork.imageData;
    const encoded = data === null || data.isNil() ? null : ObjC.unwrap(data.base64EncodedStringWithOptions(0));
    emit({ kind: "artwork", data: encoded });
  });
  $.objc_msgSend(request, "requestNowPlayingItemArtworkOnQueue:completion:", mainQueue, completion);
}

function sample() {
  const item = Request.localNowPlayingItem;
  const info = item.isNil() ? item : item.nowPlayingInfo;
  const title = info.isNil() ? null : field(info, "Title");
  if (!title) {
    requested = null;
    emit({ kind: "idle" });
    return;
  }
  const path = Request.localNowPlayingPlayerPath;
  const playing = Boolean(Request.localIsPlaying);
  const rate = Number(field(info, "PlaybackRate") || (playing ? 1 : 0));
  const timestamp = info.valueForKey(prefix + "Timestamp");
  const age = timestamp.isNil() ? 0 : -timestamp.timeIntervalSinceNow;
  const client = path.client;
  const name = client.displayName;
  emit({
    kind: "playing",
    application: name.isNil() ? "" : ObjC.unwrap(name),
    title: String(title),
    artist: String(field(info, "Artist") || ""),
    playing,
    elapsed: Number(field(info, "ElapsedTime") || 0) + (playing ? age * rate : 0),
    duration: Number(field(info, "Duration") || 0),
    rate,
  });
  const key = [title, field(info, "ArtworkIdentifier")].join("\n");
  if (key !== requested) {
    requested = key;
    requestArtwork(path, key);
  }
}

while (true) {
  try {
    sample();
  } catch (error) {
    emit({ kind: "idle" });
  }
  $.NSRunLoop.mainRunLoop.runUntilDate($.NSDate.dateWithTimeIntervalSinceNow(0.5));
}
