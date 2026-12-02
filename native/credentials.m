#import <Foundation/Foundation.h>
#import <Security/Security.h>
#import <dispatch/dispatch.h>

// Existing installations use file-based Keychain items; their UI policy is process-wide.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
static OSStatus withInteraction(BOOL allowed, OSStatus (^operation)(void)) {
    static NSObject *lock;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ lock = [NSObject new]; });
    @synchronized(lock) {
        Boolean previous = false;
        OSStatus status = SecKeychainGetUserInteractionAllowed(&previous);
        if (status != errSecSuccess) return status;
        status = SecKeychainSetUserInteractionAllowed(allowed);
        if (status != errSecSuccess) return status;
        @try {
            return operation();
        } @finally {
            SecKeychainSetUserInteractionAllowed(previous);
        }
    }
}
#pragma clang diagnostic pop

static NSMutableDictionary *lookup(const char *account) {
    return [@{(__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
              (__bridge id)kSecAttrService: @"org.quipshell.desktop",
              (__bridge id)kSecAttrAccount: [NSString stringWithUTF8String:account]} mutableCopy];
}

static int readKey(const char *account, char **value, BOOL authorize) {
    *value = NULL;
    @autoreleasepool {
        NSMutableDictionary *query = lookup(account);
        query[(__bridge id)kSecReturnData] = @YES;
        __block CFTypeRef result = NULL;
        OSStatus status = withInteraction(authorize, ^{
            return SecItemCopyMatching((__bridge CFDictionaryRef)query, &result);
        });
        if (status != errSecSuccess) return status;
        NSData *bytes = CFBridgingRelease(result);
        NSString *secret = [[NSString alloc] initWithData:bytes encoding:NSUTF8StringEncoding];
        *value = secret ? strdup(secret.UTF8String) : NULL;
        return *value ? errSecSuccess : errSecDecode;
    }
}

int qs_read_key(const char *account, char **value) { return readKey(account, value, NO); }
int qs_authorize_key(const char *account, char **value) { return readKey(account, value, YES); }

static int storeKey(const char *account, const char *value, BOOL authorize) {
    @autoreleasepool {
        NSMutableDictionary *query = lookup(account);
        NSData *data = [[NSString stringWithUTF8String:value] dataUsingEncoding:NSUTF8StringEncoding];
        NSDictionary *change = @{(__bridge id)kSecValueData: data};
        return withInteraction(authorize, ^{
            OSStatus status = SecItemUpdate((__bridge CFDictionaryRef)query, (__bridge CFDictionaryRef)change);
            if (status != errSecItemNotFound) return status;
            [query addEntriesFromDictionary:change];
            query[(__bridge id)kSecAttrAccessible] = (__bridge id)kSecAttrAccessibleWhenUnlockedThisDeviceOnly;
            return SecItemAdd((__bridge CFDictionaryRef)query, NULL);
        });
    }
}

int qs_store_key(const char *account, const char *value) { return storeKey(account, value, NO); }
int qs_authorize_store_key(const char *account, const char *value) { return storeKey(account, value, YES); }

int qs_remove_key(const char *account) {
    @autoreleasepool {
        OSStatus status = withInteraction(NO, ^{
            return SecItemDelete((__bridge CFDictionaryRef)lookup(account));
        });
        return status == errSecItemNotFound ? errSecSuccess : status;
    }
}
void qs_free_key(char *value) { free(value); }
