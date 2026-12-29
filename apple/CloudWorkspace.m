#import "CloudWorkspace.h"
#import <CommonCrypto/CommonDigest.h>
#import <TargetConditionals.h>
#if TARGET_OS_OSX
#import <AppKit/AppKit.h>
#import <Security/SecTask.h>
#import <objc/runtime.h>
#endif

NSString *const BoarCloudContainerID = @"iCloud.app.boarnote";
static NSString *const ZonePrefix = @"workspace-";
static NSString *const Descriptor = @"workspace";
static NSString *const FileType = @"WorkspaceFile";
static NSString *const WorkspaceType = @"Workspace";

static NSError *failure(NSString *message) {
    return [NSError errorWithDomain:@"app.boarnote.cloudkit" code:1
                            userInfo:@{NSLocalizedDescriptionKey: message}];
}

static BOOL cloudError(NSError *error, CKErrorCode code) {
    return [error.domain isEqualToString:CKErrorDomain] && error.code == code;
}

static BOOL validID(NSString *identifier) {
    if ([identifier isEqualToString:@"default"]) return YES;
    return identifier.length == 32 && [identifier rangeOfCharacterFromSet:
        [[NSCharacterSet characterSetWithCharactersInString:@"0123456789abcdef"] invertedSet]].location == NSNotFound;
}

static NSString *digest(NSString *value) {
    NSData *utf8 = [value dataUsingEncoding:NSUTF8StringEncoding];
    unsigned char hash[CC_SHA256_DIGEST_LENGTH];
    CC_SHA256(utf8.bytes, (CC_LONG)utf8.length, hash);
    NSMutableString *hex = [NSMutableString stringWithCapacity:sizeof(hash) * 2];
    for (NSUInteger i = 0; i < sizeof(hash); ++i) [hex appendFormat:@"%02x", hash[i]];
    return hex;
}

static void json(id value, BoarCloudResult complete) {
    NSError *error = nil;
    NSData *data = [NSJSONSerialization dataWithJSONObject:value options:0 error:&error];
    complete(data, error);
}

static CKContainer *container(void) {
    return [CKContainer containerWithIdentifier:BoarCloudContainerID];
}

static void withAccount(NSString *expected, void (^complete)(CKContainer *, NSString *, NSError *)) {
#if TARGET_OS_OSX
    SecTaskRef task = SecTaskCreateFromSelf(kCFAllocatorDefault);
    id containers = task ? CFBridgingRelease(SecTaskCopyValueForEntitlement(
        task, CFSTR("com.apple.developer.icloud-container-identifiers"), NULL)) : nil;
    if (task) CFRelease(task);
    if (![containers isKindOfClass:NSArray.class] || ![containers containsObject:BoarCloudContainerID]) {
        complete(nil, nil, failure(@"iCloud requires a signed Boar Note build with CloudKit enabled."));
        return;
    }
#endif
    CKContainer *cloud = container();
    [cloud fetchUserRecordIDWithCompletionHandler:^(CKRecordID *user, NSError *error) {
        if (error || !user) {
            complete(nil, nil, cloudError(error, CKErrorNotAuthenticated) ?
                failure(@"Sign in to iCloud on this device to use iCloud sync.") : (error ?: failure(@"iCloud is unavailable.")));
        } else if (expected.length && ![expected isEqualToString:user.recordName]) {
            complete(nil, nil, failure(@"Switch to the iCloud account that linked this workspace."));
        } else {
            complete(cloud, user.recordName, nil);
        }
    }];
}

static CKRecordZoneID *zoneID(NSString *workspace, NSString *owner) {
    return [[CKRecordZoneID alloc] initWithZoneName:[ZonePrefix stringByAppendingString:workspace]
                                         ownerName:owner.length ? owner : CKCurrentUserDefaultName];
}

static CKRecordID *recordID(NSString *name, CKRecordZoneID *zone) {
    return [[CKRecordID alloc] initWithRecordName:name zoneID:zone];
}

static void save(CKDatabase *database, CKRecord *record, void (^complete)(CKRecord *, NSError *)) {
    CKModifyRecordsOperation *operation = [[CKModifyRecordsOperation alloc] initWithRecordsToSave:@[record] recordIDsToDelete:nil];
    operation.savePolicy = CKRecordSaveIfServerRecordUnchanged;
    operation.modifyRecordsCompletionBlock = ^(NSArray<CKRecord *> *records, NSArray *deleted, NSError *error) {
        NSError *itemError = error.userInfo[CKPartialErrorsByItemIDKey][record.recordID];
        complete(records.firstObject, itemError ?: error);
    };
    [database addOperation:operation];
}

static void prepare(CKDatabase *database, CKRecordZoneID *zone, BOOL shared, BOOL create, BoarCloudResult complete) {
    if (shared) {
        [database fetchRecordWithID:recordID(CKRecordNameZoneWideShare, zone) completionHandler:^(CKRecord *record, NSError *error) {
            CKShare *share = [record isKindOfClass:CKShare.class] ? (CKShare *)record : nil;
            if (error) complete(nil, error);
            else if (!share.currentUserParticipant || share.currentUserParticipant.permission != CKShareParticipantPermissionReadWrite) {
                complete(nil, failure(@"Ask the iCloud workspace owner for permission to make changes."));
            } else complete(NSData.data, nil);
        }];
        return;
    }
    [database fetchRecordZoneWithID:zone completionHandler:^(CKRecordZone *record, NSError *error) {
        if (record) complete(NSData.data, nil);
        else if (create && cloudError(error, CKErrorZoneNotFound)) {
            [database saveRecordZone:[[CKRecordZone alloc] initWithZoneID:zone] completionHandler:^(CKRecordZone *created, NSError *error) {
                complete(created ? NSData.data : nil, error);
            }];
        } else if (cloudError(error, CKErrorZoneNotFound)) {
            complete(nil, failure(@"This workspace is no longer available in iCloud."));
        } else complete(nil, error);
    }];
}

static NSString *revision(CKRecord *record) {
    return [NSString stringWithFormat:@"%@|%@", record.recordID.recordName, record.recordChangeTag ?: @""];
}

static void listFiles(CKDatabase *database, CKRecordZoneID *zone, NSString *folder, BoarCloudResult complete) {
    NSMutableDictionary *files = [NSMutableDictionary dictionary];
    NSDateFormatter *formatter = [[NSDateFormatter alloc] init];
    formatter.locale = [NSLocale localeWithLocaleIdentifier:@"en_US_POSIX"];
    formatter.timeZone = [NSTimeZone timeZoneForSecondsFromGMT:0];
    formatter.dateFormat = @"yyyy-MM-dd'T'HH:mm:ss.SSS'Z'";
    CKFetchRecordZoneChangesConfiguration *configuration = [[CKFetchRecordZoneChangesConfiguration alloc] init];
    configuration.desiredKeys = @[@"folder", @"filename"];
    CKFetchRecordZoneChangesOperation *operation = [[CKFetchRecordZoneChangesOperation alloc]
        initWithRecordZoneIDs:@[zone] configurationsByRecordZoneID:@{zone: configuration}];
    operation.fetchAllChanges = YES;
    __block NSError *recordError = nil;
    operation.recordWasChangedBlock = ^(CKRecordID *identifier, CKRecord *record, NSError *error) {
        if (error) { recordError = error; return; }
        NSString *name = record[@"filename"];
        if (![record.recordType isEqualToString:FileType] ||
            ![record[@"folder"] isEqual:folder] || ![name isKindOfClass:NSString.class]) return;
        NSString *modified = record.modificationDate ? [formatter stringFromDate:record.modificationDate] : nil;
        files[identifier] = @{@"id": revision(record), @"name": name, @"modified": modified ?: NSNull.null};
    };
    operation.recordWithIDWasDeletedBlock = ^(CKRecordID *identifier, NSString *type) {
        [files removeObjectForKey:identifier];
    };
    __block NSError *zoneError = nil;
    operation.recordZoneFetchCompletionBlock = ^(CKRecordZoneID *id, CKServerChangeToken *token,
                                                  NSData *data, BOOL more, NSError *error) {
        zoneError = error;
    };
    operation.fetchRecordZoneChangesCompletionBlock = ^(NSError *error) {
        if (zoneError || error || recordError) complete(nil, zoneError ?: error ?: recordError);
        else json(files.allValues, complete);
    };
    [database addOperation:operation];
}

static void catalogBatch(CKDatabase *database, BOOL shared, NSArray<CKRecordID *> *ids, NSUInteger offset,
                         NSMutableArray *entries, void (^complete)(NSError *)) {
    if (offset >= ids.count) { complete(nil); return; }
    NSUInteger count = MIN(100, ids.count - offset);
    CKFetchRecordsOperation *operation = [[CKFetchRecordsOperation alloc]
        initWithRecordIDs:[ids subarrayWithRange:NSMakeRange(offset, count)]];
    operation.desiredKeys = @[@"title"];
    operation.fetchRecordsCompletionBlock = ^(NSDictionary<CKRecordID *, CKRecord *> *records, NSError *error) {
        NSDictionary *items = error.userInfo[CKPartialErrorsByItemIDKey];
        if (error && !items.count && !cloudError(error, CKErrorUnknownItem)) { complete(error); return; }
        for (NSError *itemError in items.allValues) {
            if (!cloudError(itemError, CKErrorUnknownItem) && !cloudError(itemError, CKErrorZoneNotFound)) {
                complete(itemError); return;
            }
        }
        for (CKRecord *record in records.allValues) {
            NSString *title = record[@"title"];
            if (![record.recordType isEqualToString:WorkspaceType] ||
                ![title isKindOfClass:NSString.class] || !title.length) continue;
            CKRecordZoneID *zone = record.recordID.zoneID;
            NSString *workspace = [zone.zoneName substringFromIndex:ZonePrefix.length];
            NSString *owner = shared ? zone.ownerName : @"";
            NSString *identifier = shared ?
                [digest([NSString stringWithFormat:@"%@/%@", owner, workspace]) substringToIndex:32] : workspace;
            [entries addObject:@{@"id":identifier, @"name":title, @"workspace":workspace, @"owner":owner}];
        }
        catalogBatch(database, shared, ids, offset + count, entries, complete);
    };
    [database addOperation:operation];
}

static void catalogDatabase(CKDatabase *database, BOOL shared, NSMutableArray *entries, void (^complete)(NSError *)) {
    [database fetchAllRecordZonesWithCompletionHandler:^(NSArray<CKRecordZone *> *zones, NSError *error) {
        if (error) { complete(error); return; }
        NSMutableArray *ids = [NSMutableArray array];
        for (CKRecordZone *zone in zones) {
            NSString *name = zone.zoneID.zoneName;
            if ([name hasPrefix:ZonePrefix] && validID([name substringFromIndex:ZonePrefix.length])) {
                [ids addObject:recordID(Descriptor, zone.zoneID)];
            }
        }
        catalogBatch(database, shared, ids, 0, entries, complete);
    }];
}

static void publish(CKDatabase *database, CKRecordZoneID *zone, NSString *title, BoarCloudResult complete) {
    CKRecordID *id = recordID(Descriptor, zone);
    [database fetchRecordWithID:id completionHandler:^(CKRecord *record, NSError *error) {
        if (record) { complete(NSData.data, nil); return; }
        if (!cloudError(error, CKErrorUnknownItem)) { complete(nil, error); return; }
        CKRecord *updated = [[CKRecord alloc] initWithRecordType:WorkspaceType recordID:id];
        updated[@"title"] = title;
        save(database, updated, ^(CKRecord *record, NSError *error) {
            if (record || cloudError(error, CKErrorServerRecordChanged)) complete(NSData.data, nil);
            else complete(nil, error);
        });
    }];
}

static void upload(CKDatabase *database, CKRecordZoneID *zone, NSString *folder, NSString *name,
                   NSString *expected, NSData *bytes, BoarCloudResult complete) {
    CKRecordID *id = recordID(digest([NSString stringWithFormat:@"%@/%@", folder, name]), zone);
    [database fetchRecordWithID:id completionHandler:^(CKRecord *record, NSError *error) {
        if (error && !cloudError(error, CKErrorUnknownItem)) { complete(nil, error); return; }
        if ((record && ![expected isEqualToString:revision(record)]) || (!record && expected.length)) {
            complete(nil, failure(@"An iCloud file changed during sync. Synchronize again to merge it."));
            return;
        }
        NSURL *temp = [NSURL fileURLWithPath:[NSTemporaryDirectory() stringByAppendingPathComponent:NSUUID.UUID.UUIDString]];
        NSError *writeError;
        if (![bytes writeToURL:temp options:NSDataWritingAtomic error:&writeError]) {
            complete(nil, writeError); return;
        }
        CKRecord *updated = record ?: [[CKRecord alloc] initWithRecordType:FileType recordID:id];
        updated[@"folder"] = folder;
        updated[@"filename"] = name;
        updated[@"payload"] = [[CKAsset alloc] initWithFileURL:temp];
        save(database, updated, ^(CKRecord *saved, NSError *error) {
            [NSFileManager.defaultManager removeItemAtURL:temp error:nil];
            complete(saved ? [revision(saved) dataUsingEncoding:NSUTF8StringEncoding] : nil, error);
        });
    }];
}

static void waitForSharedWorkspace(CKDatabase *database, CKRecordZoneID *zone, NSUInteger attempt,
                                   BoarCloudResult complete) {
    [database fetchRecordWithID:recordID(Descriptor, zone) completionHandler:^(CKRecord *record, NSError *error) {
        if (record) complete(NSData.data, nil);
        else if (attempt < 4 && (cloudError(error, CKErrorUnknownItem) || cloudError(error, CKErrorZoneNotFound))) {
            dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(NSEC_PER_SEC << attempt)),
                           dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
                waitForSharedWorkspace(database, zone, attempt + 1, complete);
            });
        } else complete(nil, error ?: failure(@"The shared workspace is unavailable."));
    }];
}

void BoarCloudAccept(CKShareMetadata *metadata, BoarCloudResult complete) {
    CKRecordID *shareID = metadata.share.recordID;
    if (![metadata.containerIdentifier isEqualToString:BoarCloudContainerID] ||
        ![shareID.recordName isEqualToString:CKRecordNameZoneWideShare] ||
        ![shareID.zoneID.zoneName hasPrefix:ZonePrefix] ||
        !validID([shareID.zoneID.zoneName substringFromIndex:ZonePrefix.length])) {
        complete(nil, failure(@"This invitation is not for a Boar Note workspace.")); return;
    }
    if (metadata.participantRole == CKShareParticipantRoleOwner) { complete(NSData.data, nil); return; }
    CKContainer *cloud = container();
    if (metadata.participantStatus == CKShareParticipantAcceptanceStatusAccepted) {
        waitForSharedWorkspace(cloud.sharedCloudDatabase, shareID.zoneID, 0, complete);
    } else {
        [cloud acceptShareMetadata:metadata completionHandler:^(CKShare *share, NSError *error) {
            if (share) waitForSharedWorkspace(cloud.sharedCloudDatabase, shareID.zoneID, 0, complete);
            else complete(nil, error ?: failure(@"Could not accept this invitation."));
        }];
    }
}

void BoarCloudRequest(NSDictionary<NSString *, id> *request, NSData *bytes, BoarCloudResult complete) {
    NSString *action = request[@"action"];
    NSString *name = request[@"name"] ?: @"";
    withAccount(request[@"account"], ^(CKContainer *cloud, NSString *account, NSError *error) {
        if (!cloud) { complete(nil, error ?: failure(@"iCloud is unavailable.")); return; }
        if ([action isEqualToString:@"account"]) {
            complete([account dataUsingEncoding:NSUTF8StringEncoding], nil); return;
        }
        if ([action isEqualToString:@"catalog"]) {
            NSMutableArray *entries = [NSMutableArray array];
            catalogDatabase(cloud.privateCloudDatabase, NO, entries, ^(NSError *error) {
                if (error) { complete(nil, error); return; }
                catalogDatabase(cloud.sharedCloudDatabase, YES, entries, ^(NSError *error) {
                    if (error) complete(nil, error);
                    else json(entries, complete);
                });
            });
            return;
        }
        if ([action isEqualToString:@"accept"]) {
            NSURL *url = [NSURL URLWithString:name];
            if (![url.scheme.lowercaseString isEqualToString:@"https"] ||
                ![@[@"icloud.com", @"www.icloud.com"] containsObject:url.host.lowercaseString ?: @""]) {
                complete(nil, failure(@"Paste the iCloud invitation link.")); return;
            }
            [cloud fetchShareMetadataWithURL:url completionHandler:^(CKShareMetadata *metadata, NSError *error) {
                if (!metadata) complete(nil, error ?: failure(@"Could not open this invitation."));
                else BoarCloudAccept(metadata, complete);
            }];
            return;
        }
        NSString *workspace = request[@"workspace"];
        NSString *owner = request[@"owner"];
        if (!validID(workspace)) { complete(nil, failure(@"Invalid iCloud workspace.")); return; }
        CKRecordZoneID *zone = zoneID(workspace, owner);
        BOOL shared = owner.length > 0;
        CKDatabase *database = shared ? cloud.sharedCloudDatabase : cloud.privateCloudDatabase;
        NSString *folder = request[@"folder"] ?: @"";
        if ([action isEqualToString:@"prepare"]) prepare(database, zone, shared, NO, complete);
        else if ([action isEqualToString:@"create"] && !shared) prepare(database, zone, NO, YES, complete);
        else if ([action isEqualToString:@"delete_workspace"] && !shared) {
            [database deleteRecordZoneWithID:zone completionHandler:^(CKRecordZoneID *deleted, NSError *error) {
                if (deleted || cloudError(error, CKErrorZoneNotFound)) complete(NSData.data, nil);
                else complete(nil, error ?: failure(@"Could not delete the iCloud workspace."));
            }];
        }
        else if ([action isEqualToString:@"publish"] && !shared) publish(database, zone, name, complete);
        else if ([action isEqualToString:@"list"]) listFiles(database, zone, folder, complete);
        else if ([action isEqualToString:@"upload"]) upload(database, zone, folder, name, request[@"existing"], bytes, complete);
        else if ([action isEqualToString:@"download"] || [action isEqualToString:@"delete"]) {
            NSUInteger delimiter = [name rangeOfString:@"|"].location;
            if (delimiter == NSNotFound || !delimiter || delimiter == name.length - 1) {
                complete(nil, failure(@"Invalid iCloud file reference.")); return;
            }
            CKRecordID *id = recordID([name substringToIndex:delimiter], zone);
            [database fetchRecordWithID:id completionHandler:^(CKRecord *record, NSError *error) {
                BOOL deleting = [action isEqualToString:@"delete"];
                if (deleting && cloudError(error, CKErrorUnknownItem)) { complete(NSData.data, nil); return; }
                if (!record) { complete(nil, error ?: failure(@"The iCloud file is unavailable.")); return; }
                if (![record.recordType isEqualToString:FileType] || ![revision(record) isEqualToString:name]) {
                    complete(nil, failure(@"An iCloud file changed during sync. Synchronize again to merge it.")); return;
                }
                if (deleting) {
                    [database deleteRecordWithID:id completionHandler:^(CKRecordID *deleted, NSError *error) {
                        if (deleted || cloudError(error, CKErrorUnknownItem)) complete(NSData.data, nil);
                        else complete(nil, error);
                    }];
                } else {
                    CKAsset *asset = record[@"payload"];
                    if (![asset isKindOfClass:CKAsset.class] || !asset.fileURL) {
                        complete(nil, failure(@"The iCloud file has no content.")); return;
                    }
                    NSError *readError = nil;
                    NSData *data = [NSData dataWithContentsOfURL:asset.fileURL options:0 error:&readError];
                    complete(data, readError);
                }
            }];
        } else complete(nil, failure(@"Invalid iCloud operation."));
    });
}

void BoarCloudShare(NSString *account, NSString *workspace, NSString *title,
                    void (^complete)(CKShare *, NSError *)) {
    if (!validID(workspace)) { complete(nil, failure(@"Invalid iCloud workspace.")); return; }
    withAccount(account, ^(CKContainer *cloud, NSString *user, NSError *error) {
        if (!cloud) { complete(nil, error ?: failure(@"iCloud is unavailable.")); return; }
        CKDatabase *db = cloud.privateCloudDatabase;
        CKRecordZoneID *zone = zoneID(workspace, @"");
        CKRecordID *id = recordID(CKRecordNameZoneWideShare, zone);
        [db fetchRecordWithID:id completionHandler:^(CKRecord *record, NSError *error) {
            if (cloudError(error, CKErrorUnknownItem)) {
                CKShare *share = [[CKShare alloc] initWithRecordZoneID:zone];
                share[CKShareTitleKey] = title;
                share.publicPermission = CKShareParticipantPermissionNone;
                save(db, share, ^(CKRecord *record, NSError *error) {
                    if (cloudError(error, CKErrorServerRecordChanged)) {
                        [db fetchRecordWithID:id completionHandler:^(CKRecord *record, NSError *error) {
                            complete((CKShare *)record, error);
                        }];
                    } else complete((CKShare *)record, error);
                });
            } else complete((CKShare *)record, error);
        }];
    });
}

#if TARGET_OS_OSX
typedef void (*BoarCloudCallback)(void *, const void *, size_t, const char *);

void boar_cloud_request(const uint8_t *jsonBytes, size_t jsonSize, const uint8_t *bytes, size_t size,
                        void *context, BoarCloudCallback callback) {
    @autoreleasepool {
        NSError *error;
        NSDictionary *request = [NSJSONSerialization JSONObjectWithData:
            [NSData dataWithBytes:jsonBytes length:jsonSize] options:0 error:&error];
        if (!request) { callback(context, NULL, 0, error.localizedDescription.UTF8String); return; }
        BoarCloudRequest(request, [NSData dataWithBytes:bytes length:size], ^(NSData *data, NSError *error) {
            callback(context, data.bytes, data.length, error.localizedDescription.UTF8String);
        });
    }
}

@interface BoarCloudSharingDelegate : NSObject <NSCloudSharingServiceDelegate>
@end
@implementation BoarCloudSharingDelegate
- (NSCloudKitSharingServiceOptions)optionsForSharingService:(NSSharingService *)service shareProvider:(NSItemProvider *)provider {
    return NSCloudKitSharingServiceAllowPrivate | NSCloudKitSharingServiceAllowReadWrite;
}
@end

void boar_cloud_show_sharing(const char *account, const char *workspace, const char *title,
                             void *context, BoarCloudCallback callback) {
    @autoreleasepool {
        BoarCloudShare(@(account), @(workspace), @(title), ^(CKShare *share, NSError *error) {
            dispatch_async(dispatch_get_main_queue(), ^{
                if (share) {
                    NSItemProvider *provider = [[NSItemProvider alloc] init];
                    [provider registerCloudKitShare:share container:container()];
                    NSSharingService *service = [NSSharingService sharingServiceNamed:NSSharingServiceNameCloudSharing];
                    if ([service canPerformWithItems:@[provider]]) {
                        static BoarCloudSharingDelegate *delegate;
                        if (!delegate) delegate = [[BoarCloudSharingDelegate alloc] init];
                        service.delegate = delegate;
                        [service performWithItems:@[provider]];
                        callback(context, NULL, 0, NULL);
                        return;
                    }
                }
                callback(context, NULL, 0, (error.localizedDescription ?: @"Could not open iCloud sharing.").UTF8String);
            });
        });
    }
}

static NSString *invitationResult;
static void handleInvitation(id delegate, SEL selector, NSApplication *application, CKShareMetadata *metadata) {
    BoarCloudAccept(metadata, ^(NSData *data, NSError *error) {
        dispatch_async(dispatch_get_main_queue(), ^{
            invitationResult = error ? error.localizedDescription : @"";
        });
    });
}

void boar_cloud_install_invite_handler(void) {
    id delegate = NSApplication.sharedApplication.delegate;
    if (delegate) class_addMethod(object_getClass(delegate),
        @selector(application:userDidAcceptCloudKitShareWithMetadata:), (IMP)handleInvitation, "v@:@@");
}

char *boar_cloud_take_invitation(void) {
    if (!invitationResult) return NULL;
    char *result = strdup(invitationResult.UTF8String);
    invitationResult = nil;
    return result;
}
#endif
