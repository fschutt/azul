// Passkeys (WebAuthn) through the system's Credential Manager, Android 14: the Java half of
// dll/src/desktop/extra/passkey/android.rs, which writes the requests and reads the answers.
//
// The system shows the person their password managers and hands the request to the one they pick. The app needs no
// permission and no Google service. The keys of the bundles are those of androidx.credentials (CreatePublicKeyCredentialRequest,
// GetPublicKeyCredentialOption, CreateCredentialRequest.DisplayInfo): the system's sheet and the password managers read
// them by these names. The library itself is not in the APK.

package com.azul.passkey;

import android.app.Activity;
import android.credentials.CreateCredentialException;
import android.credentials.CreateCredentialRequest;
import android.credentials.CreateCredentialResponse;
import android.credentials.CredentialManager;
import android.credentials.CredentialOption;
import android.credentials.GetCredentialException;
import android.credentials.GetCredentialRequest;
import android.credentials.GetCredentialResponse;
import android.graphics.drawable.Icon;
import android.os.Build;
import android.os.Bundle;
import android.os.CancellationSignal;
import android.os.OutcomeReceiver;

public final class AzulPasskey {

    private AzulPasskey() {}

    private static final String KEY = "androidx.credentials.BUNDLE_KEY_";
    private static final String VALUE = "androidx.credentials.BUNDLE_VALUE_SUBTYPE_";
    private static final String PUBLIC_KEY = "androidx.credentials.TYPE_PUBLIC_KEY_CREDENTIAL";

    /** Whether the system has a Credential Manager (Android 14 and later). */
    public static boolean isThere(Activity activity) {
        return Build.VERSION.SDK_INT >= 34 && Requests.manager(activity) != null;
    }

    /**
     * Shows the system's sheet for `request` (WebAuthn's JSON). `name` and `shown` are what the sheet says of the account that a
     * new passkey is for. The answer goes to `nativeAnswer`, once, with `slot`. Cancelling the signal closes the sheet.
     */
    public static CancellationSignal start(Activity activity, long slot, boolean create, String request, String name,
                                           String shown) {
        CancellationSignal signal = new CancellationSignal();
        Answer answer = new Answer(slot, create);
        activity.runOnUiThread(() -> {
            try {
                if (create) {
                    Requests.create(activity, signal, answer, request, name, shown);
                } else {
                    Requests.get(activity, signal, answer, request);
                }
            } catch (Throwable t) {
                answer.give("", t.toString());
            }
        });
        return signal;
    }

    /** The one answer of a request. */
    private static final class Answer {
        private long slot;
        private final boolean create;

        Answer(long slot, boolean create) {
            this.slot = slot;
            this.create = create;
        }

        /** `kind` is the type of the exception, null for the JSON of a credential. */
        synchronized void give(String kind, String text) {
            if (slot != 0) {
                nativeAnswer(slot, create, kind, text == null ? "" : text);
                slot = 0;
            }
        }
    }

    /** What needs Android 14: a class of its own, so that an older one never looks for these types. */
    private static final class Requests {
        static CredentialManager manager(Activity activity) {
            return activity.getSystemService(CredentialManager.class);
        }

        private static Bundle of(String subtype, String request) {
            Bundle bundle = new Bundle();
            bundle.putString(KEY + "SUBTYPE", VALUE + subtype);
            bundle.putString(KEY + "REQUEST_JSON", request);
            return bundle;
        }

        static void create(Activity activity, CancellationSignal signal, Answer answer, String request, String name,
                           String shown) {
            Bundle account = new Bundle();
            account.putCharSequence(KEY + "USER_ID", name);
            account.putCharSequence(KEY + "USER_DISPLAY_NAME", shown);
            account.putParcelable(KEY + "CREDENTIAL_TYPE_ICON",
                    Icon.createWithResource(activity, android.R.drawable.ic_lock_idle_lock));
            Bundle data = of("CREATE_PUBLIC_KEY_CREDENTIAL_REQUEST", request);
            data.putBundle(KEY + "REQUEST_DISPLAY_INFO", account);
            CreateCredentialRequest wanted = new CreateCredentialRequest.Builder(PUBLIC_KEY, data,
                    of("CREATE_PUBLIC_KEY_CREDENTIAL_REQUEST", request))
                    .setIsSystemProviderRequired(false)
                    .setAlwaysSendAppInfoToProvider(true)
                    .build();
            manager(activity).createCredential(activity, wanted, signal, activity.getMainExecutor(),
                    new OutcomeReceiver<CreateCredentialResponse, CreateCredentialException>() {
                        @Override
                        public void onResult(CreateCredentialResponse response) {
                            answer.give(null, response.getData().getString(KEY + "REGISTRATION_RESPONSE_JSON"));
                        }

                        @Override
                        public void onError(CreateCredentialException e) {
                            answer.give(e.getType(), e.getMessage());
                        }
                    });
        }

        static void get(Activity activity, CancellationSignal signal, Answer answer, String request) {
            CredentialOption option = new CredentialOption.Builder(PUBLIC_KEY,
                    of("GET_PUBLIC_KEY_CREDENTIAL_OPTION", request), of("GET_PUBLIC_KEY_CREDENTIAL_OPTION", request))
                    .setIsSystemProviderRequired(false)
                    .build();
            GetCredentialRequest wanted = new GetCredentialRequest.Builder(new Bundle()).addCredentialOption(option).build();
            manager(activity).getCredential(activity, wanted, signal, activity.getMainExecutor(),
                    new OutcomeReceiver<GetCredentialResponse, GetCredentialException>() {
                        @Override
                        public void onResult(GetCredentialResponse response) {
                            answer.give(null, response.getCredential().getData()
                                    .getString(KEY + "AUTHENTICATION_RESPONSE_JSON"));
                        }

                        @Override
                        public void onError(GetCredentialException e) {
                            answer.give(e.getType(), e.getMessage());
                        }
                    });
        }
    }

    private static native void nativeAnswer(long slot, boolean create, String kind, String text);
}
