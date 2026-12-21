// Helper of release_key_custody.py. Input on the standard input, output on the standard output, no file.
//   page   a PDF page to a grey JPEG at 300 dpi, for a printer that takes no PDF
//   read   a picture to the text of the QR code of a key part in it
//   scan   the camera to the text of the QR code of a key part held in front of it (optional: seconds, default 120)
#import <AVFoundation/AVFoundation.h>
#import <AppKit/AppKit.h>
#import <Vision/Vision.h>

static NSData *input(void) { return [[NSFileHandle fileHandleWithStandardInput] readDataToEndOfFile]; }

static void output(NSData *data) {
    [[NSFileHandle fileHandleWithStandardOutput] writeData:data];
    exit(0);
}

/// Ends the program with the text of the first QR code of a key part in the picture.
static void answerFrom(VNImageRequestHandler *handler) {
    VNDetectBarcodesRequest *request = [VNDetectBarcodesRequest new];
    request.symbologies = @[ VNBarcodeSymbologyQR ];
    [handler performRequests:@[ request ] error:nil];
    for (VNBarcodeObservation *code in request.results)
        if ([code.payloadStringValue hasPrefix:@"AZPART1:"]) output([code.payloadStringValue dataUsingEncoding:NSUTF8StringEncoding]);
}

static void page(void) {
    CGDataProviderRef provider = CGDataProviderCreateWithCFData((__bridge CFDataRef)input());
    CGPDFDocumentRef document = CGPDFDocumentCreateWithProvider(provider);
    CGPDFPageRef sheet = document ? CGPDFDocumentGetPage(document, 1) : NULL;
    if (!sheet) exit(2);
    CGFloat scale = 300.0 / 72.0;
    CGSize size = CGPDFPageGetBoxRect(sheet, kCGPDFMediaBox).size;
    CGColorSpaceRef grey = CGColorSpaceCreateDeviceGray();
    CGContextRef context = CGBitmapContextCreate(NULL, size.width * scale, size.height * scale, 8, 0, grey, (CGBitmapInfo)kCGImageAlphaNone);
    if (!context) exit(2);
    CGContextSetGrayFillColor(context, 1, 1);
    CGContextFillRect(context, CGRectMake(0, 0, size.width * scale, size.height * scale));
    CGContextScaleCTM(context, scale, scale);
    CGContextDrawPDFPage(context, sheet);
    NSMutableData *jpeg = [NSMutableData data];
    CGImageDestinationRef target = CGImageDestinationCreateWithData((__bridge CFMutableDataRef)jpeg, CFSTR("public.jpeg"), 1, NULL);
    NSDictionary *how = @{
        (id)kCGImageDestinationLossyCompressionQuality : @0.95,
        (id)kCGImagePropertyDPIWidth : @300,
        (id)kCGImagePropertyDPIHeight : @300
    };
    CGImageDestinationAddImage(target, CGBitmapContextCreateImage(context), (__bridge CFDictionaryRef)how);
    if (!CGImageDestinationFinalize(target)) exit(2);
    output(jpeg);
}

@interface Camera : NSObject <AVCaptureVideoDataOutputSampleBufferDelegate, NSWindowDelegate>
@property AVCaptureSession *session;
@property NSWindow *window;
@property _Atomic int pictures;
@end

@implementation Camera
- (void)captureOutput:(AVCaptureOutput *)from didOutputSampleBuffer:(CMSampleBufferRef)buffer fromConnection:(AVCaptureConnection *)connection {
    self.pictures = self.pictures + 1;
    CVImageBufferRef picture = CMSampleBufferGetImageBuffer(buffer);
    if (picture) answerFrom([[VNImageRequestHandler alloc] initWithCVPixelBuffer:picture options:@{}]);
}

- (void)windowWillClose:(NSNotification *)note { exit(3); }

- (void)startFor:(double)seconds {
    AVCaptureDevice *device = [AVCaptureDevice defaultDeviceWithMediaType:AVMediaTypeVideo];
    AVCaptureDeviceInput *lens = device ? [AVCaptureDeviceInput deviceInputWithDevice:device error:nil] : nil;
    if (!lens) exit(4);
    self.session = [AVCaptureSession new];
    self.session.sessionPreset = AVCaptureSessionPresetHigh;
    [self.session addInput:lens];
    AVCaptureVideoDataOutput *frames = [AVCaptureVideoDataOutput new];
    [frames setSampleBufferDelegate:self queue:dispatch_queue_create("pictures", NULL)];
    [self.session addOutput:frames];
    self.window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 960, 540) styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable backing:NSBackingStoreBuffered defer:NO];
    self.window.title = @"QR code of the key part";
    self.window.sharingType = NSWindowSharingNone;
    self.window.releasedWhenClosed = NO;
    self.window.delegate = self;
    AVCaptureVideoPreviewLayer *preview = [AVCaptureVideoPreviewLayer layerWithSession:self.session];
    self.window.contentView.wantsLayer = YES;
    preview.frame = self.window.contentView.bounds;
    [self.window.contentView.layer addSublayer:preview];
    [self.window center];
    [self.window makeKeyAndOrderFront:nil];
    [NSApp activateIgnoringOtherApps:YES];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{ [self.session startRunning]; });
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(seconds * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
        fprintf(stderr, "no part seen in %d pictures\n", self.pictures);
        exit(3);
    });
}
@end

int main(int count, const char **words) {
    @autoreleasepool {
        NSString *mode = count > 1 ? @(words[1]) : @"";
        if ([mode isEqual:@"page"]) page();
        if ([mode isEqual:@"read"]) {
            answerFrom([[VNImageRequestHandler alloc] initWithData:input() options:@{}]);
            return 3;
        }
        if (![mode isEqual:@"scan"]) {
            fprintf(stderr, "usage: release_key_helper page | read | scan [SECONDS]\n");
            return 2;
        }
        double seconds = count > 2 ? atof(words[2]) : 120;
        Camera *camera = [Camera new];
        [NSApplication sharedApplication].activationPolicy = NSApplicationActivationPolicyAccessory;
        [AVCaptureDevice requestAccessForMediaType:AVMediaTypeVideo completionHandler:^(BOOL allowed) {
            dispatch_async(dispatch_get_main_queue(), ^{ allowed ? [camera startFor:seconds] : exit(4); });
        }];
        [NSApp run];
    }
    return 0;
}
