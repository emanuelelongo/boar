#import <CloudKit/CloudKit.h>

NS_ASSUME_NONNULL_BEGIN

extern NSString *const BoarCloudContainerID;
typedef void (^BoarCloudResult)(NSData *_Nullable, NSError *_Nullable);
void BoarCloudRequest(NSDictionary<NSString *, id> *request, NSData *bytes, BoarCloudResult complete)
    __attribute__((swift_async(none)));
void BoarCloudShare(NSString *account, NSString *workspace, NSString *title,
                    void (^complete)(CKShare *_Nullable, NSError *_Nullable))
    __attribute__((swift_async(none)));
void BoarCloudAccept(CKShareMetadata *metadata, BoarCloudResult complete)
    __attribute__((swift_async(none)));

NS_ASSUME_NONNULL_END
