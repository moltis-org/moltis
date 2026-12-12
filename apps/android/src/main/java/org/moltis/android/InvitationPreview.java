package org.moltis.android;

import android.app.Activity;
import android.app.AlertDialog;
import android.text.InputFilter;
import android.text.InputType;
import android.view.View;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ScrollView;
import android.widget.TextView;

import java.net.URI;
import java.time.Instant;

/** Paste-only preview. A scan cannot authorize a connection or supply a comparison code. */
final class InvitationPreview {
    private final EditText input;
    private final TextView details;
    private final AlertDialog dialog;
    private final Runnable tick = this::checkExpiry;
    private Instant expiresAt;

    InvitationPreview(Activity activity) {
        LinearLayout content = new LinearLayout(activity);
        content.setOrientation(LinearLayout.VERTICAL);
        int padding = Math.round(20 * activity.getResources().getDisplayMetrics().density);
        content.setPadding(padding, padding, padding, padding);
        input = new EditText(activity);
        input.setHint("Paste a Moltis invitation");
        input.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_VARIATION_PASSWORD);
        input.setImeOptions(EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING);
        input.setImportantForAutofill(View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS);
        input.setSaveEnabled(false);
        input.setFilters(new InputFilter[]{new InputFilter.LengthFilter(PairingInvitation.MAX_LENGTH + 1)});
        content.addView(input);
        details = new TextView(activity);
        details.setTextIsSelectable(true);
        content.addView(details);
        ScrollView scroll = new ScrollView(activity);
        scroll.addView(content);
        dialog = new AlertDialog.Builder(activity).setTitle("Pairing invitation")
                .setMessage("Preview only. Relay enrollment is unavailable in this build.")
                .setView(scroll).setPositiveButton("Preview", null).setNegativeButton("Close", null).create();
        dialog.getWindow().addFlags(WindowManager.LayoutParams.FLAG_SECURE);
        dialog.setOnDismissListener(ignored -> clear());
        dialog.show();
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener(ignored -> parse());
    }

    private void parse() {
        try {
            PairingInvitation preview = PairingInvitation.parse(input.getText().toString(), Instant.now());
            input.setVisibility(View.GONE);
            dialog.getButton(AlertDialog.BUTTON_POSITIVE).setVisibility(View.GONE);
            StringBuilder text = new StringBuilder("Host fingerprint from invitation\n")
                    .append(preview.displayFingerprint()).append("\n\nRelays");
            for (URI origin : preview.relays) text.append('\n').append(origin);
            details.setText(text.append("\n\nExpires at ").append(preview.expiresAt).toString());
            expiresAt = preview.expiresAt;
            checkExpiry();
        } catch (PairingInvitation.Failure failure) {
            details.setText(failure.getMessage());
        } finally {
            input.setText("");
        }
    }

    private void checkExpiry() {
        if (expiresAt.isAfter(Instant.now())) details.postDelayed(tick, 1000);
        else details.setText(PairingInvitation.EXPIRED);
    }

    private void clear() {
        details.removeCallbacks(tick);
        input.setText("");
    }

    void dismiss() {
        clear();
        dialog.dismiss();
    }
}
