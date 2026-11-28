;;; omnivox-voices.el --- Define Omnivox voice parameters -*- lexical-binding: t; -*-
;;
;; Description:  Module to set up Omnivox voices and personalities
;; Keywords: Voice, Personality, Omnivox
;;
;; Omnivox is a cross-platform Emacspeak speech server written in Rust.
;; It supports macOS (AVSpeechSynthesizer), Windows (WinRT), and
;; espeak-ng as a cross-platform engine.  Rate uses a 0-100 integer
;; scale (50 = normal speed), divided by 100 server-side.

;;;   Copyright:

;; Copyright (C) 1995 -- 2024, T. V. Raman
;; All Rights Reserved.
;;
;; This file is not part of GNU Emacs, but the same permissions apply.
;;
;; GNU Emacs is free software; you can redistribute it and/or modify
;; it under the terms of the GNU General Public License as published by
;; the Free Software Foundation; either version 2, or (at your option)
;; any later version.
;;
;; GNU Emacs is distributed in the hope that it will be useful,
;; but WITHOUT ANY WARRANTY; without even the implied warranty of
;; MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
;; GNU General Public License for more details.
;;
;; You should have received a copy of the GNU General Public License
;; along with GNU Emacs; see the file COPYING.  If not, write to
;; the Free Software Foundation, 51 Franklin Street, Fifth Floor,
;; Boston, MA 02110-1301, USA.

;;; Commentary:
;; This module defines the various voices used in voice-lock mode
;; by the Omnivox TTS engine.
;;
;; Self-registering: this file hooks into Emacspeak automatically.
;; No need to modify Emacspeak Lisp files.  Make `emacspeak-preamble'
;; available on `load-path', then require this adapter before
;; `emacspeak-setup' completes:
;;
;;   (add-to-list 'load-path "/path/to/omnivox/elisp")
;;   (require 'omnivox-voices)
;;
;; Omnivox inline codes:
;;   [{voice <id>}]    -- switch to an ID reported by --list-voices
;;   [[pitch <float>]] -- set pitch multiplier (1.0 = normal)
;;
;; Voice querying:
;;   Voices are queried from the omnivox executable at runtime via
;;   --list-voices-alist.  The available voices vary by platform
;;   and installed voice packs.
;;
;; Customization:
;;   M-x customize-group RET omnivox RET
;;   All settings are in the `omnivox' customization group.
;;
;; Settings are sent to the running Omnivox process via protocol commands.
;; Process selection, startup engine choice, and notification-process channel
;; routing remain launcher/CLI/environment responsibilities.

;;; Code:

;;  Required modules:

(eval-when-compile (require 'cl-lib))
(require 'emacspeak-preamble)
(cl-declaim  (optimize  (safety 0) (speed 3)))

;;;  Self-registration with emacspeak:
;;
;; These hooks run when emacspeak's modules load, injecting omnivox
;; support without modifying emacspeak source files.

(defun omnivox--voice-setup-advice (orig-fn)
  "Advice around `voice-setup' to handle omnivox.
If `dtk-program' matches \"omnivox\", configure omnivox and skip
the original dispatcher.  Otherwise delegate to ORIG-FN."
  (cl-declare (special dtk-program))
  (if (string-match "omnivox" dtk-program)
      (omnivox-configure-tts)
    (funcall orig-fn)))

(with-eval-after-load 'voice-setup
  (advice-add 'voice-setup :around #'omnivox--voice-setup-advice))

(with-eval-after-load 'dtk-speak
  (cl-declare (special tts-multi-engines))
  ;; Register omnivox as a multi-capable engine so tts-multistream-p returns t.
  ;; Emacspeak's dtk-notify-initialize already sets OMNIVOX_AUDIO_TARGET from
  ;; tts-notification-device — no additional advice needed.
  (cl-pushnew "omnivox" tts-multi-engines :test #'string=))

;;;  Customization group:

(defgroup omnivox nil
  "Omnivox cross-platform Emacspeak speech server."
  :group 'tts
  :prefix "omnivox-")

;;; omnivox:
;;;###autoload
(defun omnivox ()
  "Omnivox TTS."
  (interactive)
  (omnivox-configure-tts)
  (ems--fastload "voice-defs")
  (dtk-select-server "omnivox")
  (dtk-initialize))

;;;  Available voices (queried from server):

(defvar omnivox-available-voices nil
  "List of voices available from the omnivox server.
Each entry is (ID NAME LANGUAGE QUALITY).
Populated by `omnivox-refresh-voices'.")

(defun omnivox--find-executable ()
  "Find the omnivox executable.
Checks `emacspeak-servers-directory' first, then PATH."
  (cl-declare (special emacspeak-servers-directory))
  (let ((in-servers (expand-file-name "omnivox" emacspeak-servers-directory)))
    (if (file-executable-p in-servers)
        in-servers
      (executable-find "omnivox"))))

(defun omnivox-query-voices ()
  "Query available voices from the omnivox executable.
Returns a list of (ID NAME LANGUAGE QUALITY) entries."
  (let ((exe (omnivox--find-executable)))
    (when exe
      (condition-case nil
          (let* ((raw (shell-command-to-string
                       (format "%s --list-voices-alist 2>/dev/null" exe)))
                 ;; Find the start of the alist in case piper/ONNX printed
                 ;; anything to stdout before our output.
                 (start (string-search "(" raw)))
            (when start
              (car (read-from-string raw start))))
        (error nil)))))

;;;###autoload
(defun omnivox-refresh-voices ()
  "Refresh the list of available voices from the server."
  (interactive)
  (setq omnivox-available-voices (omnivox-query-voices))
  (when (called-interactively-p 'interactive)
    (message "Found %d voices" (length omnivox-available-voices))))

(defun omnivox-voice-ids ()
  "Return the exact physical voice IDs reported by the server."
  (unless omnivox-available-voices
    (omnivox-refresh-voices))
  (mapcar #'car omnivox-available-voices))

;;;###autoload
(defun omnivox-list-voices ()
  "Display available voices in a help buffer."
  (interactive)
  (unless omnivox-available-voices
    (omnivox-refresh-voices))
  (with-help-window "*Omnivox Voices*"
    (with-current-buffer "*Omnivox Voices*"
      (insert (format "Omnivox: %d voices available\n\n"
                      (length omnivox-available-voices)))
      (let ((current-lang ""))
        (dolist (v omnivox-available-voices)
          (let ((id (nth 0 v))
                (name (nth 1 v))
                (lang (nth 2 v))
                (quality (nth 3 v)))
            (unless (string= lang current-lang)
              (unless (string-empty-p current-lang) (insert "\n"))
              (insert (format "%s:\n" lang))
              (setq current-lang lang))
            (insert (format "  %-30s  %s  %s\n" id name quality))))))))

;;;  Customizations:

(defconst omnivox--minimum-speech-rate 0
  "Minimum rate accepted by the Emacspeak compatibility adapter.")

(defconst omnivox--maximum-speech-rate 100
  "Maximum rate accepted by the Emacspeak compatibility adapter.")

(defun omnivox--clamp-speech-rate (rate)
  "Clamp RATE to the adapter's advertised zero-to-100 scale."
  (max omnivox--minimum-speech-rate
       (min omnivox--maximum-speech-rate rate)))

(defcustom omnivox-notification-channel "left"
  "Audio channel for the omnivox notification TTS server.
This value is passed as OMNIVOX_AUDIO_TARGET when the notification
server process is spawned.  Emacspeak routes notification speech
(buffer position announcements, etc.) through a second omnivox
process on this channel, leaving the main speech on both channels.
Typical values: \"left\", \"right\", \"both\"."
  :group 'omnivox
  :type '(choice (const "left") (const "right") (const "both")))

(defcustom omnivox-speech-rate 60
  "Default speech rate for Omnivox.
Value is an integer on a 0-100 scale where 50 is normal speed,
higher is faster and lower is slower."
  :group 'omnivox
  :type 'integer
  :set #'(lambda (sym val)
           (let ((rate (omnivox--clamp-speech-rate val)))
             (set-default sym rate)
             (when (and (string-match "omnivox\\'" dtk-program)
                        (boundp 'dtk-speaker-process)
                        (process-live-p dtk-speaker-process))
               (setq dtk-speech-rate rate)
               (setq-default dtk-speech-rate rate)
               (omnivox--send (format "tts_set_speech_rate %s" rate))))))

(defcustom omnivox-voice-id ""
  "Default physical voice for the active Omnivox engine in Emacspeak.
Use an exact ID from that engine's inventory in `omnivox-list-voices'.
For eSpeak on a Mac, start the server with OMNIVOX_ENGINE=espeak.
An empty string means use the server default.
An explicit eSpeak ID enables Emacspeak's ACSS voice styles.
Use `omnivox-select-voice' to interactively choose from available voices."
  :group 'omnivox
  :type 'string
  :set #'(lambda (sym val)
           (set-default sym val)
           (when (and (string-match "omnivox\\'" dtk-program)
                      (not (string-empty-p val))
                      (boundp 'dtk-speaker-process)
                      (process-live-p dtk-speaker-process))
             (omnivox--send (format "tts_set_voice %s" val)))))

(defcustom omnivox-pitch 1.0
  "Default pitch multiplier for Omnivox.
1.0 is normal pitch.  Range 0.5 (low) to 2.0 (high)."
  :group 'omnivox
  :type 'float
  :set #'(lambda (sym val)
           (set-default sym val)
           (when (and (string-match "omnivox\\'" dtk-program)
                      (boundp 'dtk-speaker-process)
                      (process-live-p dtk-speaker-process))
             (omnivox--send (format "tts_set_pitch_multiplier %s" val)))))

(defcustom omnivox-voice-volume 1.0
  "Default voice volume for Omnivox.
Float from 0.0 (silent) to 1.0 (full)."
  :group 'omnivox
  :type 'float
  :set #'(lambda (sym val)
           (set-default sym val)
           (when (and (string-match "omnivox\\'" dtk-program)
                      (boundp 'dtk-speaker-process)
                      (process-live-p dtk-speaker-process))
             (omnivox--send (format "tts_set_voice_volume %s" val)))))

(defcustom omnivox-tone-volume 0.1
  "Default tone volume for Omnivox.
Float from 0.0 (silent) to 1.0 (full)."
  :group 'omnivox
  :type 'float
  :set #'(lambda (sym val)
           (set-default sym val)
           (when (and (string-match "omnivox\\'" dtk-program)
                      (boundp 'dtk-speaker-process)
                      (process-live-p dtk-speaker-process))
             (omnivox--send (format "tts_set_tone_volume %s" val)))))

(defcustom omnivox-sound-volume 0.5
  "Default sound/audio-icon volume for Omnivox.
Float from 0.0 (silent) to 1.0 (full)."
  :group 'omnivox
  :type 'float
  :set #'(lambda (sym val)
           (set-default sym val)
           (when (and (string-match "omnivox\\'" dtk-program)
                      (boundp 'dtk-speaker-process)
                      (process-live-p dtk-speaker-process))
             (omnivox--send (format "tts_set_sound_volume %s" val)))))

;;;  Interactive commands (omnivox-specific, no dtk confusion):

(defun omnivox--send (command)
  "Send COMMAND string to the running omnivox process."
  (cl-declare (special dtk-speaker-process))
  (when (and (boundp 'dtk-speaker-process)
             (process-live-p dtk-speaker-process))
    (process-send-string
     dtk-speaker-process
     (concat command "\n"))))

;;; Control protocol

(defconst omnivox--control-max-payload-bytes (* 256 1024)
  "Maximum decoded JSON size accepted by the Omnivox control protocol.")

(defun omnivox--encode-control-request (request)
  "Encode REQUEST as UTF-8 JSON and Base64 without line wrapping."
  (let ((payload (encode-coding-string (json-serialize request) 'utf-8 t)))
    (when (> (string-bytes payload) omnivox--control-max-payload-bytes)
      (error "Omnivox control request exceeds its size limit"))
    (base64-encode-string payload t)))

(defun omnivox--decode-control-response (payload)
  "Decode Base64 JSON PAYLOAD into a plist."
  (when (> (string-bytes payload)
           (* 4 (ceiling omnivox--control-max-payload-bytes 3)))
    (error "Encoded Omnivox control response exceeds its size limit"))
  (let ((decoded (base64-decode-string payload)))
    (when (> (string-bytes decoded) omnivox--control-max-payload-bytes)
      (error "Decoded Omnivox control response exceeds its size limit"))
    (json-parse-string (decode-coding-string decoded 'utf-8 t)
                       :object-type 'plist :array-type 'list
                       :null-object :null :false-object :false)))

(defun omnivox--control-request (process request &optional timeout)
  "Send REQUEST to PROCESS and wait up to TIMEOUT seconds (default 2)."
  (unless (process-live-p process)
    (error "Omnivox process is not running"))
  (when (process-get process 'omnivox--control-busy)
    (error "Omnivox control request already pending"))
  (let* ((id (1+ (or (process-get process 'omnivox--control-request-id) 0)))
         (payload (omnivox--encode-control-request
                   (append (list :protocol_version 1 :request_id id) request)))
         (filter (or (process-filter process)
                     #'internal-default-process-filter))
         (deadline (+ (float-time) (or timeout 2)))
         (output "") (offset 0) overflow response)
    (process-put process 'omnivox--control-request-id id)
    (process-put process 'omnivox--control-busy t)
    (unwind-protect
        (progn
          (set-process-filter
           process
           (lambda (_process chunk)
             (if (> (+ (string-bytes output) (string-bytes chunk))
                    (* 2 omnivox--control-max-payload-bytes))
                 (setq overflow t)
               (setq output (concat output chunk)))))
          (process-send-string
           process (concat "omnivox_control {" payload "}\n"))
          (while (and (not response) (not overflow)
                      (< (float-time) deadline))
            (while (and (not response)
                        (string-match
                         "^__OMNIVOX_CONTROL__ \\([^\r\n]*\\)\r?\n"
                         output offset))
              (let* ((start (match-beginning 0))
                     (end (match-end 0))
                     (reply (omnivox--decode-control-response
                             (match-string 1 output))))
                (setq offset end)
                (when (eql (plist-get reply :request_id) id)
                  (setq response reply
                        output (concat (substring output 0 start)
                                       (substring output end)))
                  (unless (eql (plist-get reply :protocol_version) 1)
                    (error "Unsupported Omnivox control protocol")))))
            (unless response
              (unless (process-live-p process)
                (error "Omnivox exited before replying"))
              (accept-process-output process 0.05)))
          (when overflow
            (error "Omnivox control output exceeds its size limit"))
          (unless response (error "Omnivox control request timed out"))
          (when (equal (plist-get response :type) "error")
            (error "Omnivox: %s" (plist-get response :message)))
          response)
      (set-process-filter process filter)
      (process-put process 'omnivox--control-busy nil)
      (unless (string-empty-p output)
        (funcall filter process output)))))

(defun omnivox--control-capabilities (process)
  "Query and cache PROCESS's control capabilities."
  (or (process-get process 'omnivox--control-capabilities)
      (let ((reply (omnivox--control-request process '(:type "capabilities"))))
        (unless (and (equal (plist-get reply :type) "capabilities")
                     (member 1 (plist-get reply :supported_protocol_versions)))
          (error "Invalid Omnivox capabilities response"))
        (process-put process 'omnivox--control-capabilities reply)
        reply)))

(defun omnivox--register-logical-voices (process definitions)
  "Replace PROCESS's logical voices with DEFINITIONS and return registration."
  (let ((supported
         (plist-get (omnivox--control-capabilities process) :features)))
    (unless (and (member "logical_voice_registration" supported)
                 (member "logical_voice_routing" supported))
      (error "Omnivox does not support logical voices")))
  (let ((generation
         (1+ (or (process-get process 'omnivox--registry-generation) 0))))
    ;; A lost reply can still mean the server accepted this generation.
    (process-put process 'omnivox--registry-generation generation)
    (let* ((reply (omnivox--control-request
                   process
                   (list :type "register_logical_voices"
                         :registry_generation generation
                         :definitions (vconcat definitions))))
           (registration (plist-get reply :registration)))
      (unless (and (equal (plist-get reply :type) "logical_voices_registered")
                   (eql (plist-get registration :registry_generation)
                        generation))
        (error "Invalid Omnivox logical voice registration response"))
      registration)))

;;;###autoload
(defun omnivox-select-voice ()
  "Interactively select a voice from the server's available voices."
  (interactive)
  (unless omnivox-available-voices
    (omnivox-refresh-voices))
  (unless omnivox-available-voices
    (error "No voices available from omnivox"))
  (let* ((candidates
          (mapcar (lambda (v)
                    (let ((id (nth 0 v))
                          (name (nth 1 v))
                          (quality (nth 3 v)))
                      (cons (format "%s [%s %s]" id name quality) id)))
                  omnivox-available-voices))
         (choice (completing-read "Voice: " candidates nil t))
         (voice-id (cdr (assoc choice candidates))))
    (when voice-id
      (omnivox--send (format "tts_set_voice %s" voice-id))
      (setq omnivox-voice-id voice-id)
      (message "Requested Omnivox voice %s" voice-id))))

;;;###autoload
(defun omnivox-set-pitch (pitch)
  "Set Omnivox pitch multiplier to PITCH (0.5-2.0, 1.0 = normal)."
  (interactive "nPitch multiplier (0.5-2.0): ")
  (omnivox--send (format "tts_set_pitch_multiplier %s" pitch))
  (message "Pitch set to %s" pitch))

;;;###autoload
(defun omnivox-set-voice-volume (vol)
  "Set Omnivox voice volume to VOL (0.0-1.0)."
  (interactive "nVoice volume (0.0-1.0): ")
  (omnivox--send (format "tts_set_voice_volume %s" vol))
  (message "Voice volume set to %s" vol))

;;;###autoload
(defun omnivox-set-tone-volume (vol)
  "Set Omnivox tone volume to VOL (0.0-1.0)."
  (interactive "nTone volume (0.0-1.0): ")
  (omnivox--send (format "tts_set_tone_volume %s" vol))
  (message "Tone volume set to %s" vol))

;;;###autoload
(defun omnivox-set-sound-volume (vol)
  "Set Omnivox sound/audio-icon volume to VOL (0.0-1.0)."
  (interactive "nSound volume (0.0-1.0): ")
  (omnivox--send (format "tts_set_sound_volume %s" vol))
  (message "Sound volume set to %s" vol))

;;;###autoload
(defun omnivox-set-rate (rate)
  "Set Omnivox speech rate to RATE (0-100, 50 = normal speed)."
  (interactive "nSpeech rate (0-100): ")
  (cl-declare (special dtk-speech-rate))
  (let ((rate (omnivox--clamp-speech-rate rate)))
    (set-default 'omnivox-speech-rate rate)
    (setq dtk-speech-rate rate)
    (setq-default dtk-speech-rate rate)
    (omnivox--send (format "tts_set_speech_rate %s" rate))
    (message "Rate set to %s" rate)))

;;;###autoload
(defun omnivox-faster ()
  "Increase Omnivox speech rate by one step."
  (interactive)
  (cl-declare (special dtk-speech-rate dtk-speech-rate-step))
  (omnivox-set-rate (+ dtk-speech-rate dtk-speech-rate-step)))

;;;###autoload
(defun omnivox-slower ()
  "Decrease Omnivox speech rate by one step."
  (interactive)
  (cl-declare (special dtk-speech-rate dtk-speech-rate-step))
  (omnivox-set-rate (- dtk-speech-rate dtk-speech-rate-step)))

;;;###autoload
(defun omnivox-stop ()
  "Stop Omnivox speech immediately."
  (interactive)
  (dtk-stop))

;;;###autoload
(defun omnivox-speak-line ()
  "Speak the current line via Omnivox."
  (interactive)
  (dtk-speak-line))

;;;###autoload
(defun omnivox-status ()
  "Show current Omnivox settings."
  (interactive)
  (cl-declare (special dtk-speech-rate))
  (message "Requested voice: %s | Rate: %s | Pitch: %s | Volumes: voice=%s tone=%s sound=%s"
           (if (string-empty-p omnivox-voice-id) "default" omnivox-voice-id)
           dtk-speech-rate
           omnivox-pitch
           omnivox-voice-volume
           omnivox-tone-volume
           omnivox-sound-volume))

;;;   voice table

(defvar omnivox-voice-string "[[pitch 1]]"
  "Default Omnivox tag for the default voice.
Resets pitch to normal.  The actual voice is set via `omnivox-voice-id'.")

(defvar omnivox-voice-table (make-hash-table)
  "Association between symbols and strings to set Omnivox voices.
The string can set any voice parameter.")

(defvar omnivox--acss-styles (make-hash-table)
  "ACSS styles available for logical voice registration.")

(defun omnivox-define-voice (name command-string)
  "Define an Omnivox voice named NAME.
This voice will be set by sending the string
COMMAND-STRING to the TTS engine."
  (cl-declare (special omnivox-voice-table))
  (remhash name omnivox--acss-styles)
  (puthash name command-string omnivox-voice-table))

(defun omnivox--sync-espeak-styles (process)
  "Register current styles with PROCESS when its copy is out of date."
  (condition-case err
      (let (definitions)
        (maphash
         (lambda (name style)
           (push (omnivox--espeak-voice-definition
                  name style omnivox-voice-id) definitions))
         omnivox--acss-styles)
        (setq definitions
              (vconcat
               (cl-sort definitions #'string<
                        :key (lambda (voice) (plist-get voice :id)))))
        (unless (equal definitions
                       (process-get process 'omnivox--style-definitions))
          (process-put process 'omnivox--style-definitions definitions)
          (process-put process 'omnivox--styles-ready nil)
          (omnivox--register-logical-voices process definitions)
          (process-put process 'omnivox--styles-ready t)))
    (error
     (process-put process 'omnivox--styles-ready nil)
     (display-warning 'omnivox
                      (format "Using legacy voices: %s"
                              (error-message-string err)))))
  (process-get process 'omnivox--styles-ready))

(defun omnivox-get-voice-command-internal (name)
  "Retrieve command string for voice NAME."
  (cl-declare (special omnivox-voice-table))
  (cond
   ((listp name)
    (mapconcat #'omnivox-get-voice-command name " "))
   (t (or (gethash name omnivox-voice-table)
          omnivox-voice-string))))

(defun omnivox-get-voice-command (name)
  "Retrieve command string for voice NAME."
  (cl-declare (special dtk-speaker-process))
  (if (listp name)
      (mapconcat #'omnivox-get-voice-command name " ")
    (let ((legacy (omnivox-get-voice-command-internal name))
          (process (and (boundp 'dtk-speaker-process) dtk-speaker-process)))
      (cond
       ((and (process-live-p process)
             (string-prefix-p "espeak:" omnivox-voice-id)
             (gethash name omnivox--acss-styles)
             (omnivox--sync-espeak-styles process))
        (format "[[logical_voice %s]] [[pitch 1]]" name))
       ((and (process-live-p process)
             (process-get process 'omnivox--style-definitions)
             (not (string-empty-p omnivox-voice-id)))
        ;; Physical selection clears the preceding logical style.
        ;; Append it so an explicit physical voice in LEGACY takes priority.
        (concat legacy (format " [{voice %s}]" omnivox-voice-id)))
       (t legacy)))))

(defun omnivox-voice-defined-p (name)
  "Check if there is a voice named NAME defined."
  (cl-declare (special omnivox-voice-table))
  (gethash name omnivox-voice-table))

;;;  voice definitions

;; the predefined voices:
(omnivox-define-voice 'paul omnivox-voice-string)

;;;   Mapping css parameters to tts codes

;;;  voice family codes

(defun omnivox-get-family-code (name)
  "Get control code for voice family NAME."
  (omnivox-get-voice-command-internal name))

;;;   hash table for mapping families to their dimensions

(defvar omnivox-css-code-tables (make-hash-table)
  "Hash table holding vectors of Omnivox codes.
Keys are symbols of the form <FamilyName-Dimension>.
Values are vectors holding the control codes for the 10 settings.")

(defun omnivox-css-set-code-table (family dimension table)
  "Set up voice FAMILY.
Argument DIMENSION is the dimension being set,
and TABLE gives the values along that dimension."
  (cl-declare (special omnivox-css-code-tables))
  (let ((key (intern (format "%s-%s" family dimension))))
    (puthash key table omnivox-css-code-tables)))

(defun omnivox-css-get-code-table (family dimension)
  "Retrieve table of values for specified FAMILY and DIMENSION."
  (cl-declare (special omnivox-css-code-tables))
  (let ((key (intern (format "%s-%s" family dimension))))
    (gethash key omnivox-css-code-tables)))

;;;   average pitch

;; Omnivox uses a pitch multiplier (float) where 1.0 is normal.
;; We map CSS average-pitch settings 0-9 to pitch multiplier values:
;;   0 = 0.5 (very low), 5 = 1.0 (normal), 9 = 2.0 (very high)

;;;   paul average pitch

(let ((table (make-vector 10 "")))
  (mapc
   #'(lambda (setting)
       (aset table
             (cl-first setting)
             (format " [[pitch %s]] "
                     (cl-second setting))))
   '(
     (0 0.5)
     (1 0.6)
     (2 0.7)
     (3 0.8)
     (4 0.9)
     (5 1.0)
     (6 1.2)
     (7 1.4)
     (8 1.7)
     (9 2.0)))
  (omnivox-css-set-code-table 'paul 'average-pitch table))

(defun omnivox-get-average-pitch-code (value family)
  "Get AVERAGE-PITCH code for specified VALUE and FAMILY."
  (or family (setq family 'paul))
  (if value
      (aref (omnivox-css-get-code-table family 'average-pitch)
            value)
    ""))

;;;   pitch range

;; Legacy inline codes have no pitch-range control.

(let ((table (make-vector 10 "")))
  (omnivox-css-set-code-table 'paul 'pitch-range table))

(defun omnivox-get-pitch-range-code (value family)
  "Get pitch-range code for specified VALUE and FAMILY."
  (or family (setq family 'paul))
  (if value
      (aref (omnivox-css-get-code-table family 'pitch-range)
            value)
    ""))

;;;   stress

;; Omnivox does not currently support stress control.
;; These are no-ops that produce empty strings.

(let ((table (make-vector 10 "")))
  (omnivox-css-set-code-table 'paul 'stress table))

(defun omnivox-get-stress-code (value family)
  "Get stress code for specified VALUE and FAMILY."
  (or family (setq family 'paul))
  (if value
      (aref (omnivox-css-get-code-table family 'stress)
            value)
    ""))

;;;   richness

;; Legacy inline codes have no richness control.

(let ((table (make-vector 10 "")))
  (omnivox-css-set-code-table 'paul 'richness table))

(defun omnivox-get-richness-code (value family)
  "Get richness code for specified VALUE and FAMILY."
  (or family (setq family 'paul))
  (if value
      (aref (omnivox-css-get-code-table family 'richness)
            value)
    ""))

;;;   omnivox-define-voice-from-acss

(defun omnivox--espeak-voice-definition (name style voice-id)
  "Build logical voice NAME from STYLE for the eSpeak VOICE-ID."
  (unless (string-prefix-p "espeak:" voice-id)
    (error "Expected an eSpeak voice ID: %s" voice-id))
  (let ((pitch (acss-average-pitch style))
        (range (acss-pitch-range style))
        (richness (acss-richness style)))
    (dolist (value (list pitch range richness))
      (unless (or (null value) (and (integerp value) (<= 0 value 9)))
        (error "ACSS level must be an integer from 0 to 9: %s" value)))
    (list :id (symbol-name name)
          :preferences (vector (list :kind "exact" :engine_id "espeak"
                                     :voice_id voice-id))
          :acss
          (append
           ;; Keep Omnivox's existing pitch scale.
           (when pitch (list :average_pitch (/ pitch 9.0)))
           (when range
             (list :pitch_range
                   (/ (aref [0 10 17 25 37 50 60 70 80 90] range) 100.0)))
           ;; eSpeak implements richness as volume; Omnivox maps 1.0 to 200.
           (when richness (list :volume (/ (1+ richness) 20.0)))))))

(defun omnivox-define-voice-from-acss (name style)
  "Define NAME to be an Omnivox voice as specified by settings in STYLE."
  (let* ((family (acss-family style))
         (command
          (concat
           (omnivox-get-family-code family)
           (omnivox-get-average-pitch-code (acss-average-pitch style) family)
           (omnivox-get-pitch-range-code (acss-pitch-range style) family)
           (omnivox-get-stress-code (acss-stress style) family)
           (omnivox-get-richness-code (acss-richness style) family))))
    (omnivox-define-voice name command)
    (puthash name (copy-sequence style) omnivox--acss-styles)))

;;;  Configure TTS:
;;;###autoload
(defun omnivox-configure-tts ()
  "Configure TTS to use Omnivox.
Sends defcustom settings to the already-running omnivox process
via protocol commands."
  (cl-declare (special tts-default-speech-rate
                       tts-default-voice
                       tts-notification-device))
  (setq tts-default-voice 'paul)
  ;; Tell emacspeak this engine supports a second notification stream.
  ;; dtk-notify-initialize reads tts-notification-device and passes it as
  ;; OMNIVOX_AUDIO_TARGET to the second process automatically.
  (setq tts-notification-device omnivox-notification-channel)
  (fset 'tts-voice-defined-p 'omnivox-voice-defined-p)
  (fset 'tts-get-voice-command 'omnivox-get-voice-command)
  (fset 'tts-define-voice-from-acss 'omnivox-define-voice-from-acss)
  (ems--fastload "voice-defs")
  ;; Apply rate — dtk-speech-rate is a buffer-local integer used by
  ;; dtk-interp-sync via tts_sync_state on every utterance.  Must set
  ;; BOTH the current-buffer value and the global default, otherwise
  ;; buffers created before configure-tts keep the old default (100).
  ;; Omnivox uses 0-100 integer scale (divided by 100 server-side).
  (cl-declare (special dtk-speech-rate dtk-speech-rate-base dtk-speech-rate-step))
  (setq tts-default-speech-rate omnivox-speech-rate)
  (set-default 'tts-default-speech-rate omnivox-speech-rate)
  (setq dtk-speech-rate omnivox-speech-rate)
  (setq-default dtk-speech-rate omnivox-speech-rate)
  (setq dtk-speech-rate-base 20)
  (setq dtk-speech-rate-step 5)
  (dtk-unicode-update-untouched-charsets
   '(ascii latin-iso8859-1 latin-iso8859-15 latin-iso8859-9
           eight-bit-graphic))
  (setq emacspeak-play-program nil)
  ;; Send settings to the running omnivox process via protocol commands.
  ;; The process was already started by dtk-make-process before voice-setup
  ;; called us, so protocol commands are the reliable way to configure it.
  (omnivox--send (format "tts_set_speech_rate %s" omnivox-speech-rate))
  (omnivox--send (format "tts_set_pitch_multiplier %s" omnivox-pitch))
  (omnivox--send (format "tts_set_voice_volume %s" omnivox-voice-volume))
  (omnivox--send (format "tts_set_tone_volume %s" omnivox-tone-volume))
  (omnivox--send (format "tts_set_sound_volume %s" omnivox-sound-volume))
  (unless (string-empty-p omnivox-voice-id)
    (omnivox--send (format "tts_set_voice %s" omnivox-voice-id)))
  ;; Query available voices
  (omnivox-refresh-voices)
  ;; Start the notification server.  dtk-initialize already ran before
  ;; voice-setup called us, so tts-multistream-p missed its window.
  ;; Call dtk-notify-initialize directly; it is idempotent (kills any old
  ;; notify process first).
  (when (fboundp 'dtk-notify-initialize)
    (dtk-notify-initialize)))

(provide 'omnivox-voices)
