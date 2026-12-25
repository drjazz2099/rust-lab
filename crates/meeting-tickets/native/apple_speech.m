#import <Foundation/Foundation.h>
#import <Speech/Speech.h>
#include <dispatch/dispatch.h>
#include <stdlib.h>
#include <string.h>

static char *dup_nsstring(NSString *s) {
    if (!s) s = @"";
    const char *utf8 = [s UTF8String];
    if (!utf8) utf8 = "";
    size_t len = strlen(utf8);
    char *copy = (char *)malloc(len + 1);
    if (!copy) return NULL;
    memcpy(copy, utf8, len + 1);
    return copy;
}

static char *json_response(NSDictionary *dict) {
    NSError *err = nil;
    NSData *data = [NSJSONSerialization dataWithJSONObject:dict options:0 error:&err];
    if (!data || err) {
        return dup_nsstring(@"{\"ok\":false,\"error\":\"JSON serialisation failed\"}");
    }
    NSString *str = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    return dup_nsstring(str);
}

static SFSpeechRecognizer *make_recognizer(const char *locale_utf8, NSString **resolved_locale) {
    NSString *requested = (locale_utf8 && locale_utf8[0] != '\0')
        ? [NSString stringWithUTF8String:locale_utf8]
        : @"en-GB";
    if (!requested || requested.length == 0) {
        requested = @"en-GB";
    }

    NSLocale *loc = [NSLocale localeWithLocaleIdentifier:requested];
    SFSpeechRecognizer *rec = [[SFSpeechRecognizer alloc] initWithLocale:loc];
    if (rec && rec.isAvailable) {
        if (resolved_locale) *resolved_locale = requested;
        return rec;
    }

    // Fallback to en-US if requested locale is unavailable.
    NSLocale *fallback = [NSLocale localeWithLocaleIdentifier:@"en-US"];
    SFSpeechRecognizer *fallbackRec = [[SFSpeechRecognizer alloc] initWithLocale:fallback];
    if (resolved_locale) *resolved_locale = @"en-US";
    return fallbackRec;
}

// Probes Apple Speech.framework availability and on-device model support without prompting TCC.
char *apple_speech_status(const char *locale_utf8) {
    @autoreleasepool {
        NSString *resolved = @"en-GB";
        SFSpeechRecognizer *rec = make_recognizer(locale_utf8, &resolved);
        SFSpeechRecognizerAuthorizationStatus auth = [SFSpeechRecognizer authorizationStatus];
        NSString *authName = @"not_determined";
        switch (auth) {
            case SFSpeechRecognizerAuthorizationStatusAuthorized: authName = @"authorized"; break;
            case SFSpeechRecognizerAuthorizationStatusDenied: authName = @"denied"; break;
            case SFSpeechRecognizerAuthorizationStatusRestricted: authName = @"restricted"; break;
            default: authName = @"not_determined"; break;
        }

        BOOL available = (rec != nil && rec.isAvailable);
        BOOL onDevice = (rec != nil && rec.supportsOnDeviceRecognition);

        return json_response(@{
            @"ok": @(YES),
            @"available": @(available),
            @"on_device": @(onDevice),
            @"locale": resolved ?: @"en-GB",
            @"auth": authName,
            @"backend": onDevice
                ? @"Apple Speech.framework (on-device)"
                : @"Apple Speech.framework"
        });
    }
}

// Transcribes a local WAV file using Apple's Speech.framework (SFSpeechRecognizer).
// Prefers on-device recognition whenever the locale supports it.
char *apple_speech_transcribe_wav(const char *wav_path_utf8, const char *locale_utf8, int on_device_only) {
    @autoreleasepool {
        if (!wav_path_utf8 || wav_path_utf8[0] == '\0') {
            return json_response(@{ @"ok": @(NO), @"error": @"WAV path is empty" });
        }

        NSString *path = [NSString stringWithUTF8String:wav_path_utf8];
        if (!path || ![[NSFileManager defaultManager] fileExistsAtPath:path]) {
            return json_response(@{
                @"ok": @(NO),
                @"error": [NSString stringWithFormat:@"WAV file not found: %@", path ?: @"(null)"]
            });
        }

        // 1. Check / request macOS Speech Recognition authorisation.
        __block SFSpeechRecognizerAuthorizationStatus authStatus = [SFSpeechRecognizer authorizationStatus];
        if (authStatus == SFSpeechRecognizerAuthorizationStatusNotDetermined) {
            __block BOOL authDone = NO;
            dispatch_semaphore_t authSem = dispatch_semaphore_create(0);
            [SFSpeechRecognizer requestAuthorization:^(SFSpeechRecognizerAuthorizationStatus status) {
                authStatus = status;
                authDone = YES;
                dispatch_semaphore_signal(authSem);
            }];

            if ([NSThread isMainThread]) {
                NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:60.0];
                while (!authDone && [[NSDate date] compare:deadline] == NSOrderedAscending) {
                    [[NSRunLoop currentRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.05]];
                }
            } else {
                dispatch_semaphore_wait(authSem, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(60 * NSEC_PER_SEC)));
            }
        }

        if (authStatus != SFSpeechRecognizerAuthorizationStatusAuthorized) {
            return json_response(@{
                @"ok": @(NO),
                @"error": @"macOS Speech Recognition permission was not granted. Enable it in System Settings -> Privacy & Security -> Speech Recognition, then try again."
            });
        }

        // 2. Build recogniser for the requested locale.
        NSString *resolvedLocale = @"en-GB";
        SFSpeechRecognizer *recognizer = make_recognizer(locale_utf8, &resolvedLocale);
        if (!recognizer || !recognizer.isAvailable) {
            return json_response(@{
                @"ok": @(NO),
                @"error": [NSString stringWithFormat:@"Apple Speech recogniser is unavailable for locale '%@'", resolvedLocale]
            });
        }

        BOOL supportsOnDevice = recognizer.supportsOnDeviceRecognition;
        if (on_device_only && !supportsOnDevice) {
            return json_response(@{
                @"ok": @(NO),
                @"error": [NSString stringWithFormat:@"Locale '%@' does not have an offline Apple Speech asset installed. Switch to en-GB/en-US or enable Dictation for this language in macOS System Settings.", resolvedLocale]
            });
        }

        NSURL *fileURL = [NSURL fileURLWithPath:path];
        SFSpeechURLRecognitionRequest *request = [[SFSpeechURLRecognitionRequest alloc] initWithURL:fileURL];
        request.shouldReportPartialResults = NO;
        if (@available(macOS 13.0, *)) {
            request.addsPunctuation = YES;
        }
        if (supportsOnDevice) {
            request.requiresOnDeviceRecognition = YES;
        }

        // 3. Execute recognition task and wait for final transcript.
        __block NSString *finalText = nil;
        __block NSString *errorText = nil;
        __block BOOL finished = NO;
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);

        SFSpeechRecognitionTask *task = [recognizer recognitionTaskWithRequest:request
                                                                 resultHandler:^(SFSpeechRecognitionResult * _Nullable result, NSError * _Nullable error) {
            if (result) {
                NSString *best = result.bestTranscription.formattedString;
                if (best && best.length > 0) {
                    finalText = [best copy];
                }
                if (result.isFinal) {
                    finished = YES;
                    dispatch_semaphore_signal(sem);
                }
            }
            if (error) {
                errorText = [error.localizedDescription copy];
                finished = YES;
                dispatch_semaphore_signal(sem);
            }
        }];

        if ([NSThread isMainThread]) {
            NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:120.0];
            while (!finished && [[NSDate date] compare:deadline] == NSOrderedAscending) {
                [[NSRunLoop currentRunLoop] runUntilDate:[NSDate dateWithTimeIntervalSinceNow:0.05]];
            }
        } else {
            dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, (int64_t)(120 * NSEC_PER_SEC)));
        }

        if (!finished) {
            [task cancel];
            return json_response(@{
                @"ok": @(NO),
                @"error": @"Apple Speech transcription timed out after 120 seconds."
            });
        }

        if (finalText && finalText.length > 0) {
            return json_response(@{
                @"ok": @(YES),
                @"text": finalText,
                @"locale": resolvedLocale,
                @"on_device": @(supportsOnDevice),
                @"backend": supportsOnDevice
                    ? [NSString stringWithFormat:@"Apple Speech.framework (%@, on-device)", resolvedLocale]
                    : [NSString stringWithFormat:@"Apple Speech.framework (%@)", resolvedLocale]
            });
        }

        return json_response(@{
            @"ok": @(NO),
            @"error": errorText ?: @"No speech was detected in the recording. Check your microphone input and try speaking a little louder."
        });
    }
}

void apple_speech_free_string(char *ptr) {
    if (ptr) free(ptr);
}
