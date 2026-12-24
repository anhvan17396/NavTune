// Runs inside /usr/bin/osascript. macOS only tells its own programs what is playing, and offers no public API for
// it, so NavTune asks this small script. It prints one JSON object per line whenever the track or the playback state
// changes, takes commands on standard input ("toggle", "next", "previous"), and exits when NavTune closes that pipe.
ObjC.import('Foundation');
ObjC.import('stdlib');

function run() {
    const stdout = $.NSFileHandle.fileHandleWithStandardOutput;
    const stdin = $.NSFileHandle.fileHandleWithStandardInput;
    const print = (text) => stdout.writeData($(text + '\n').dataUsingEncoding($.NSUTF8StringEncoding));
    const fail = (error) => {
        print(JSON.stringify({ error: String(error) }));
        $.exit(1);
    };
    const text = (value) => {
        const unwrapped = value === undefined || value.isNil() ? '' : ObjC.unwrap(value);
        return typeof unwrapped === 'string' ? unwrapped.trim() : '';
    };

    const PLAYING = 1;
    let state = 0;
    let lastInfo = '';
    let lastArtwork = '';

    // Reports what the controller knows now, if it differs from the last report.
    const report = (controller) => {
        const response = controller.response;
        if (response.isNil()) return;
        const queue = response.playbackQueue;
        const items = queue.isNil() ? undefined : queue.contentItems;
        const info = {};
        let artwork;
        if (items !== undefined && !items.isNil() && Number(items.count) > 0) {
            const item = items.objectAtIndex(0);
            const metadata = item.nowPlayingInfo;
            if (!metadata.isNil()) {
                info.title = text(metadata.objectForKey('kMRMediaRemoteNowPlayingInfoTitle'));
                info.artist = text(metadata.objectForKey('kMRMediaRemoteNowPlayingInfoArtist'));
            }
            if (!item.artwork.isNil() && !item.artwork.imageData.isNil()) artwork = item.artwork.imageData;
        }
        if (info.title) {
            const path = response.playerPath;
            const client = path.isNil() ? undefined : path.client;
            if (client !== undefined && !client.isNil()) {
                // Web views play through a helper process; the parent is the app the user knows.
                info.app = text(client.parentApplicationBundleIdentifier) || text(client.bundleIdentifier);
                info.source = text(client.displayName);
            }
            info.playing = state === PLAYING;
        }
        const line = JSON.stringify(info);
        const track = info.title ? info.app + '\n' + info.title + '\n' + info.artist : '';
        const artworkKey = artwork === undefined ? '' : track + '\n' + Number(artwork.length);
        const newArtwork = artworkKey !== '' && artworkKey !== lastArtwork;
        if (line === lastInfo && !newArtwork) return;
        lastInfo = line;
        if (newArtwork) {
            lastArtwork = artworkKey;
            info.artwork = ObjC.unwrap(artwork.base64EncodedStringWithOptions(0));
        }
        print(JSON.stringify(info));
    };
    const callback = (types, body) => ({
        types: ['void', types],
        implementation: function (...args) {
            try { body(...args); } catch (error) { fail(error); }
        },
    });
    const refresh = (controller) => report(controller);

    try {
        const framework = $.NSBundle.bundleWithPath('/System/Library/PrivateFrameworks/MediaRemote.framework/');
        if (framework.isNil() || !framework.load) return fail('MediaRemote is not available');
        const find = (name) => {
            const found = $.NSClassFromString(name);
            if (found.isNil && found.isNil()) throw new Error(name + ' is missing');
            return found;
        };
        ObjC.registerSubclass({
            name: 'NavTuneNowPlaying',
            methods: {
                'controller:didLoadResponse:': callback(['id', 'id'], (controller, response) => {
                    state = Number(response.playbackState);
                    report(controller);
                }),
                'controller:playbackStateDidChangeFrom:to:': callback(['id', 'uint32', 'uint32'], (controller, _, to) => {
                    state = Number(to);
                    report(controller);
                }),
                'controller:playbackQueueDidChangeFrom:to:': callback(['id', 'id', 'id'], refresh),
                'controller:contentItemsDidUpdate:': callback(['id', 'id'], refresh),
                'controller:didLoadArtworkForContentItems:': callback(['id', 'id'], refresh),
                'controller:playerPathDidChange:': callback(['id', 'id'], refresh),
                'controller:didFailWithError:': callback(['id', 'id'], (_, error) => fail(text(error.localizedDescription))),
                'commandsAvailable:': callback(['id'], () => {
                    const data = stdin.availableData;
                    if (Number(data.length) === 0) $.exit(0);
                    const lines = ObjC.unwrap($.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding));
                    for (const line of String(lines).split('\n')) {
                        const command = { toggle: 2, next: 4, previous: 5 }[line.trim()];
                        if (command !== undefined) controller.sendCommandOptionsCompletion(command, $(), $());
                    }
                    stdin.waitForDataInBackgroundAndNotify;
                }),
            },
        });

        const configuration = find('MRNowPlayingControllerConfiguration').alloc
            .initWithDestination(find('MRDestination').localDestination);
        configuration.requestPlaybackQueue = true;
        configuration.requestPlaybackState = true;
        configuration.requestClientProperties = true;
        const request = find('MRPlaybackQueueRequest').alloc.initWithRange($.NSMakeRange(0, 1));
        request.includeMetadata = true;
        request.artworkWidth = 600;
        request.artworkHeight = 600;
        configuration.playbackQueueRequest = request;

        const controller = find('MRNowPlayingController').alloc.initWithConfiguration(configuration);
        const delegate = $.NavTuneNowPlaying.alloc.init;
        // Without this the callbacks only arrive once the run loop ends.
        controller.workerQueue = $.NSOperationQueue.mainQueue.underlyingQueue;
        controller.delegate = delegate;

        $.NSNotificationCenter.defaultCenter.addObserverSelectorNameObject(
            delegate, 'commandsAvailable:', 'NSFileHandleDataAvailableNotification', stdin);
        stdin.waitForDataInBackgroundAndNotify;
        controller.beginLoadingUpdates;
        $.NSRunLoop.currentRunLoop.run;
    } catch (error) {
        fail(error);
    }
}
