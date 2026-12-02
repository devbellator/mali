#import <Foundation/Foundation.h>
#import <Security/Security.h>

static NSMutableDictionary *lookup(const char *account) {
    return [@{(__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
              (__bridge id)kSecAttrService: @"org.quipshell.desktop",
              (__bridge id)kSecAttrAccount: [NSString stringWithUTF8String:account]} mutableCopy];
}

int qs_read_key(const char *account, char **value) {
    @autoreleasepool {
        NSMutableDictionary *query = lookup(account);
        query[(__bridge id)kSecReturnData] = @YES;
        CFTypeRef result = NULL;
        OSStatus status = SecItemCopyMatching((__bridge CFDictionaryRef)query, &result);
        if (status != errSecSuccess) return status;
        NSData *bytes = CFBridgingRelease(result);
        NSString *secret = [[NSString alloc] initWithData:bytes encoding:NSUTF8StringEncoding];
        *value = secret ? strdup(secret.UTF8String) : NULL;
        return *value ? errSecSuccess : errSecDecode;
    }
}

int qs_store_key(const char *account, const char *value) {
    @autoreleasepool {
        NSMutableDictionary *query = lookup(account);
        NSData *data = [[NSString stringWithUTF8String:value] dataUsingEncoding:NSUTF8StringEncoding];
        NSDictionary *change = @{(__bridge id)kSecValueData: data};
        OSStatus status = SecItemUpdate((__bridge CFDictionaryRef)query, (__bridge CFDictionaryRef)change);
        if (status != errSecItemNotFound) return status;
        [query addEntriesFromDictionary:change];
        query[(__bridge id)kSecAttrAccessible] = (__bridge id)kSecAttrAccessibleWhenUnlockedThisDeviceOnly;
        return SecItemAdd((__bridge CFDictionaryRef)query, NULL);
    }
}

int qs_remove_key(const char *account) {
    @autoreleasepool {
        OSStatus status = SecItemDelete((__bridge CFDictionaryRef)lookup(account));
        return status == errSecItemNotFound ? errSecSuccess : status;
    }
}
void qs_free_key(char *value) { free(value); }
