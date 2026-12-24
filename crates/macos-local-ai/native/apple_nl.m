#import <Foundation/Foundation.h>
#import <NaturalLanguage/NaturalLanguage.h>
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

// Returns a heap-allocated UTF-8 JSON string describing language, sentiment, and entities.
// Caller must free with apple_nl_free_string().
char *apple_nl_analyze(const char *input_utf8) {
    @autoreleasepool {
        NSString *text = input_utf8 ? [NSString stringWithUTF8String:input_utf8] : @"";
        if (!text) text = @"";

        // 1. Dominant language detection
        NLLanguageRecognizer *recognizer = [[NLLanguageRecognizer alloc] init];
        [recognizer processString:text];
        NLLanguage dominant = [recognizer dominantLanguage];
        NSString *lang = dominant ? dominant : @"und";
        NSDictionary<NLLanguage, NSNumber *> *hyps = [recognizer languageHypothesesWithMaximum:1];
        double lang_conf = (dominant && hyps[dominant]) ? [hyps[dominant] doubleValue] : 0.0;

        // 2. Paragraph-level sentiment score (-1.0 to 1.0)
        NLTagger *sentimentTagger = [[NLTagger alloc] initWithTagSchemes:@[NLTagSchemeSentimentScore]];
        sentimentTagger.string = text;
        NSRange fullRange = NSMakeRange(0, text.length);
        double sentiment = 0.0;
        if (text.length > 0) {
            NLTag scoreTag = [sentimentTagger tagAtIndex:0
                                                    unit:NLTokenUnitParagraph
                                                  scheme:NLTagSchemeSentimentScore
                                              tokenRange:NULL];
            if (scoreTag) {
                sentiment = [scoreTag doubleValue];
            }
        }

        // 3. Named entity extraction (Person, Place, Organisation)
        NLTagger *nerTagger = [[NLTagger alloc] initWithTagSchemes:@[NLTagSchemeNameType]];
        nerTagger.string = text;
        NSMutableArray<NSDictionary *> *entities = [NSMutableArray array];
        NLTaggerOptions options = NLTaggerOmitPunctuation | NLTaggerOmitWhitespace | NLTaggerJoinNames;
        [nerTagger enumerateTagsInRange:fullRange
                                   unit:NLTokenUnitWord
                                 scheme:NLTagSchemeNameType
                                options:options
                             usingBlock:^(NLTag tag, NSRange tokenRange, BOOL *stop) {
            if (!tag) return;
            NSString *kind = nil;
            if ([tag isEqualToString:NLTagPersonalName]) kind = @"person";
            else if ([tag isEqualToString:NLTagPlaceName]) kind = @"place";
            else if ([tag isEqualToString:NLTagOrganizationName]) kind = @"organisation";
            if (!kind) return;
            NSString *token = [text substringWithRange:tokenRange];
            [entities addObject:@{ @"text": token, @"kind": kind }];
        }];

        NSDictionary *payload = @{
            @"language": lang,
            @"language_confidence": @(lang_conf),
            @"sentiment": @(sentiment),
            @"entities": entities,
            @"backend": @"Apple NaturalLanguage.framework (on-device)"
        };

        NSError *err = nil;
        NSData *jsonData = [NSJSONSerialization dataWithJSONObject:payload options:0 error:&err];
        if (!jsonData || err) {
            return dup_nsstring(@"{\"error\":\"JSON serialisation failed\"}");
        }
        NSString *jsonStr = [[NSString alloc] initWithData:jsonData encoding:NSUTF8StringEncoding];
        return dup_nsstring(jsonStr);
    }
}

void apple_nl_free_string(char *ptr) {
    if (ptr) free(ptr);
}
