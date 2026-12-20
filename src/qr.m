#import <AppKit/AppKit.h>
#import <CoreImage/CoreImage.h>

// The caller keeps the input alive for this synchronous call
static NSImage *makeImage(const unsigned char *bytes, size_t length) {
    NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:length freeWhenDone:NO];
    CIFilter *qr = [CIFilter filterWithName:@"CIQRCodeGenerator"];
    [qr setValue:data forKey:@"inputMessage"];
    [qr setValue:@"M" forKey:@"inputCorrectionLevel"];
    CIImage *source = qr.outputImage;
    if (!source) {
        return nil;
    }

    CGRect bounds = CGRectInset(source.extent, -4, -4);
    CIImage *white = [[CIImage imageWithColor:CIColor.whiteColor] imageByCroppingToRect:bounds];
    CIImage *image = [[source imageByCompositingOverImage:white]
        imageByApplyingTransform:CGAffineTransformMakeScale(6, 6)];
    CIContext *context = [CIContext contextWithOptions:@{
        kCIContextUseSoftwareRenderer: @YES, kCIContextCacheIntermediates: @NO
    }];
    CGImageRef bitmap = [context createCGImage:image fromRect:image.extent];
    if (!bitmap) {
        return nil;
    }
    NSImage *result = [[NSImage alloc] initWithCGImage:bitmap size:image.extent.size];
    CGImageRelease(bitmap);
    return result;
}

int display_qr(const unsigned char *bytes, size_t length, int demo) {
    @autoreleasepool {
        NSApplication *app = [NSApplication sharedApplication];
        [app setActivationPolicy:NSApplicationActivationPolicyAccessory];
        NSImage *image = makeImage(bytes, length);
        if (!image) {
            return -1;
        }
        NSAlert *panel = [[NSAlert alloc] init];
        panel.messageText = demo ? @"演练 · 公开测试码" : @"Steam Guard · 仅用 1Password 扫描";
        panel.informativeText = demo
            ? @"请勿绑定真实账号。对照终端的五位码，演练后放弃编辑或删除测试条目。"
            : @"在对应的登录条目中添加一次性密码。请勿截图、录屏或分享。90 秒后自动隐藏。";
        panel.accessoryView = [NSImageView imageViewWithImage:image];
        [panel.accessoryView setFrameSize:image.size];
        [panel addButtonWithTitle:@"已扫码，返回终端"];
        [panel addButtonWithTitle:@"暂时隐藏"];
        panel.window.restorable = NO;
        panel.window.hidesOnDeactivate = NO;
        [app activateIgnoringOtherApps:YES];

        NSTimer *timer = [NSTimer timerWithTimeInterval:90 repeats:NO block:^(NSTimer * __unused t) {
            [app abortModal];
        }];
        [NSRunLoop.currentRunLoop addTimer:timer forMode:NSModalPanelRunLoopMode];
        NSModalResponse answer = [panel runModal];
        [timer invalidate];
        [panel.window orderOut:nil];
        panel.accessoryView = nil;
        return answer == NSAlertFirstButtonReturn ? 1 : 0;
    }
}
