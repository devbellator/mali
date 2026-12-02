#import <Foundation/Foundation.h>
#import <Security/Security.h>
#include <assert.h>
#include <unistd.h>

static SecKeychainRef isolated;
static BOOL expectInteraction = NO;
static unsigned calls;
static void checkPolicy(void) {
    Boolean allowed;
    assert(SecKeychainGetUserInteractionAllowed(&allowed) == errSecSuccess);
    assert(allowed == expectInteraction);
    calls++;
}
static NSDictionary *isolatedQuery(CFDictionaryRef query, BOOL adding) {
    NSMutableDictionary *copy = [(__bridge NSDictionary *)query mutableCopy];
    if (adding) copy[(__bridge id)kSecUseKeychain] = (__bridge id)isolated;
    else copy[(__bridge id)kSecMatchSearchList] = @[(__bridge id)isolated];
    return copy;
}
static OSStatus isolatedCopy(CFDictionaryRef q, CFTypeRef *r) {
    checkPolicy();
    return SecItemCopyMatching((__bridge CFDictionaryRef)isolatedQuery(q, NO), r);
}
static OSStatus isolatedAdd(CFDictionaryRef q, CFTypeRef *r) {
    checkPolicy();
    return SecItemAdd((__bridge CFDictionaryRef)isolatedQuery(q, YES), r);
}
static OSStatus isolatedUpdate(CFDictionaryRef q, CFDictionaryRef change) {
    checkPolicy();
    return SecItemUpdate((__bridge CFDictionaryRef)isolatedQuery(q, NO), change);
}
static OSStatus isolatedDelete(CFDictionaryRef q) {
    checkPolicy();
    return SecItemDelete((__bridge CFDictionaryRef)isolatedQuery(q, NO));
}
// Keep production queries out of the user's Keychain search list.
#define SecItemCopyMatching isolatedCopy
#define SecItemAdd isolatedAdd
#define SecItemUpdate isolatedUpdate
#define SecItemDelete isolatedDelete
#include "credentials.m"
#undef SecItemCopyMatching
#undef SecItemAdd
#undef SecItemUpdate
#undef SecItemDelete

int main(void) {
    @autoreleasepool {
        char directory[] = "/tmp/mali-credentials-XXXXXX";
        assert(mkdtemp(directory));
        NSString *path = [[NSString stringWithUTF8String:directory] stringByAppendingPathComponent:@"isolated.keychain"];
        const char password[] = "temporary-test-only";
        OSStatus created = SecKeychainCreate(path.fileSystemRepresentation, sizeof(password) - 1, password, NO, NULL, &isolated);
        if (created != errSecSuccess) { fprintf(stderr, "Temporary keychain creation failed: %d\n", (int)created); rmdir(directory); return 1; }
        assert(qs_store_key("test", "first") == errSecSuccess);
        char *value = NULL;
        assert(qs_read_key("test", &value) == errSecSuccess);
        assert(strcmp(value, "first") == 0);
        qs_free_key(value);
        assert(qs_store_key("test", "second") == errSecSuccess);
        assert(SecKeychainSetUserInteractionAllowed(false) == errSecSuccess);
        expectInteraction = YES;
        assert(qs_authorize_key("test", &value) == errSecSuccess);
        qs_free_key(value);
        assert(qs_authorize_store_key("test", "authorized") == errSecSuccess);
        Boolean restored = true;
        assert(SecKeychainGetUserInteractionAllowed(&restored) == errSecSuccess && !restored);
        assert(SecKeychainSetUserInteractionAllowed(true) == errSecSuccess);
        expectInteraction = NO;
        assert(SecKeychainLock(isolated) == errSecSuccess);
        int readStatus = qs_read_key("test", &value);
        int writeStatus = qs_store_key("test", "third");
        int deleteStatus = qs_remove_key("test");
        assert(readStatus != errSecSuccess && value == NULL);
        assert(writeStatus != errSecSuccess);
        restored = false;
        assert(SecKeychainGetUserInteractionAllowed(&restored) == errSecSuccess && restored);
        assert(SecKeychainUnlock(isolated, sizeof(password) - 1, password, YES) == errSecSuccess);
        assert(qs_remove_key("test") == errSecSuccess);
        assert(qs_read_key("test", &value) == errSecItemNotFound && value == NULL);
        assert(SecKeychainDelete(isolated) == errSecSuccess);
        CFRelease(isolated);
        rmdir(directory);
        printf("PASS: %u isolated operations; locked read=%d write=%d delete=%d; UI policy restored\n", calls, readStatus, writeStatus, deleteStatus);
    }
}
