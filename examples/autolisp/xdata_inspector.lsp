;;; SPDX-License-Identifier: MIT OR Apache-2.0
;;;
;;; XDATA Inspector & Safe Attachment Routine for CADCraft AutoLISP
;;;
;;; Demonstrates CADCraft's extended data (-3 group) workflow:
;;;   - Registering an application ID with (regapp app-name)
;;;   - Reading all application payloads with (entget ename '("*"))
;;;   - Attaching group -3 XDATA (1000 string, 1040 real, 1070 integer) via
;;;     entmod without disturbing other applications on the same entity
;;;   - Explicitly respecting CADCraft's model-managed XDATA protection:
;;;       * "ACAD" XDATA on DIMENSION entities is generated from the model
;;;         and refused by entmod/entmake.
;;;       * "ACAD" runs containing a DSTYLE list ((1000 . "DSTYLE")
;;;         (1002 . "{") ...) on LEADER entities hold dimension-style overrides
;;;         and are also refused as raw XDATA edits.
;;;     To keep those runs intact, this routine:
;;;       1. Never re-submits reserved "ACAD" runs in entmod.
;;;       2. Reads base entity geometry with (entget ename) (no app list) and
;;;          appends only the target custom application under -3, letting
;;;          CADCraft preserve all other applications automatically.
;;;
;;; Usage inside CADCraft:
;;;   (load "examples/autolisp/xdata_inspector.lsp")
;;;   XDATA_TAG_LAST      ; attach sample EXAMPLE_META XDATA to (entlast)
;;;   XDATA_INSPECT       ; inspect all entities carrying XDATA
;;;   XDATA_CLEAR_LAST    ; remove EXAMPLE_META XDATA from (entlast)

(setq *xdata-demo-app* "EXAMPLE_META")

;;; Return T when APP-GROUPS contains a DSTYLE override block:
;;; (1000 . "DSTYLE") followed by (1002 . "{").
(defun xdata--has-dstyle-p (app-groups / cursor cur nxt found)
  (setq cursor app-groups
        found nil)
  (while (and cursor (not found))
    (setq cur (car cursor)
          nxt (cadr cursor))
    (if (and (listp cur)
             (= (car cur) 1000)
             (= (strcase (vl-princ-to-string (cdr cur))) "DSTYLE")
             (listp nxt)
             (= (car nxt) 1002)
             (= (vl-princ-to-string (cdr nxt)) "{"))
      (setq found T)
    )
    (setq cursor (cdr cursor))
  )
  found
)

;;; Return T when APP-NAME / APP-GROUPS is protected model-managed XDATA for
;;; entity type ETYPE under CADCraft's entmod rules.
(defun xdata--model-protected-p (etype app-name app-groups / up-type up-app)
  (setq up-type (strcase etype)
        up-app (strcase app-name))
  (cond
    ((and (= up-app "ACAD") (= up-type "DIMENSION"))
      T)
    ((and (= up-app "ACAD")
          (= up-type "LEADER")
          (xdata--has-dstyle-p app-groups))
      T)
    (T nil)
  )
)

;;; Format a single XDATA dotted pair or point list for display.
(defun xdata--format-pair (pair / code val)
  (setq code (car pair)
        val (cdr pair))
  (strcat "(" (itoa code) " . " (vl-princ-to-string val) ")")
)

;;; Inspect all XDATA applications on ENAME via (entget ename '("*")).
;;; Returns the number of application runs found on ENAME.
(defun xdata-inspect-entity (ename / edata etype handle layer xd-entry apps
                                     app app-name groups protected-flag count pair)
  (setq edata (entget ename '("*"))
        count 0)
  (if edata
    (progn
      (setq etype (cdr (assoc 0 edata))
            handle (cdr (assoc 5 edata))
            layer (cdr (assoc 8 edata))
            xd-entry (assoc -3 edata))
      (if xd-entry
        (progn
          (setq apps (cdr xd-entry)
                count (length apps))
          (princ (strcat "\nEntity " (if etype etype "UNKNOWN")
                         " | Handle: " (if handle handle "n/a")
                         " | Layer: " (if layer layer "0")))
          (foreach app apps
            (setq app-name (car app)
                  groups (cdr app)
                  protected-flag (xdata--model-protected-p
                                   (if etype etype "")
                                   app-name
                                   groups))
            (princ (strcat "\n  APP: " app-name
                           (if protected-flag
                             " [PROTECTED: model-managed ACAD/DSTYLE]"
                             "")))
            (foreach pair groups
              (princ (strcat "\n    " (xdata--format-pair pair)))
            )
          )
        )
      )
    )
  )
  count
)

;;; Safely attach custom XDATA (1000 string, 1040 real, 1070 integer) to ENAME.
;;; Refuses writes targeting the reserved "ACAD" application so model-managed
;;; DIMENSION and LEADER DSTYLE overrides are never disturbed.
;;; Returns the modified entity list on success, or nil on refusal/failure.
(defun xdata-attach (ename app-name tag-text scale-real rev-int
                     / up-app reg-res base-list xd-group updated result)
  (if (null ename)
    (progn
      (princ "\n[XDATA] No entity provided.")
      nil
    )
    (progn
      (setq up-app (strcase app-name))
      (if (= up-app "ACAD")
        (progn
          (princ "\n[XDATA] Refused: application \"ACAD\" is reserved (DIMENSION/LEADER DSTYLE protection).")
          nil
        )
        (progn
          ;; regapp returns APP-NAME when newly registered, or nil when already
          ;; present in the drawing's APPID table.
          (setq reg-res (regapp app-name))
          (if reg-res
            (princ (strcat "\n[XDATA] Registered new APPID: " reg-res))
            (if (tblsearch "APPID" app-name)
              (princ (strcat "\n[XDATA] APPID already registered: " app-name))
              (princ (strcat "\n[XDATA] Warning: could not verify APPID: " app-name))
            )
          )

          ;; Fetch base entity list WITHOUT -3 so entmod only updates APP-NAME
          ;; and leaves all other applications (including ACAD/DSTYLE) intact.
          (setq base-list (entget ename))
          (if (null base-list)
            (progn
              (princ "\n[XDATA] Unable to read entity list.")
              nil
            )
            (progn
              (setq xd-group (list -3
                                   (list app-name
                                         (cons 1000 tag-text)
                                         (cons 1040 (float scale-real))
                                         (cons 1070 rev-int)))
                    updated (append base-list (list xd-group))
                    result (entmod updated))
              (if result
                (princ (strcat "\n[XDATA] Attached " app-name " payload via entmod."))
                (princ (strcat "\n[XDATA] entmod refused XDATA update for " app-name "."))
              )
              result
            )
          )
        )
      )
    )
  )
)

;;; Safely remove APP-NAME's XDATA from ENAME using CADCraft's empty-group form:
;;; (-3 ("APP")). Refuses removing the reserved "ACAD" application.
(defun xdata-remove (ename app-name / base-list cleared result)
  (cond
    ((null ename)
      (princ "\n[XDATA] No entity provided.")
      nil)
    ((= (strcase app-name) "ACAD")
      (princ "\n[XDATA] Refused: cannot strip reserved \"ACAD\" application.")
      nil)
    (T
      (setq base-list (entget ename))
      (if (null base-list)
        nil
        (progn
          (setq cleared (append base-list (list (list -3 (list app-name))))
                result (entmod cleared))
          (if result
            (princ (strcat "\n[XDATA] Removed " app-name " XDATA from entity."))
            (princ (strcat "\n[XDATA] entmod refused removal of " app-name "."))
          )
          result
        )
      )
    )
  )
)

;;; Command: inspect all main entities in the drawing that carry XDATA.
(defun c:XDATA_INSPECT (/ ename edata etype ent-with-xd app-total found)
  (setq ename (entnext)
        ent-with-xd 0
        app-total 0)
  (princ "\n=== XDATA Inspector ===")
  (while ename
    (setq edata (entget ename))
    (if edata
      (progn
        (setq etype (cdr (assoc 0 edata)))
        (if (and etype (not (member (strcase etype) '("ATTRIB" "SEQEND"))))
          (progn
            (setq found (xdata-inspect-entity ename))
            (if (> found 0)
              (setq ent-with-xd (1+ ent-with-xd)
                    app-total (+ app-total found))
            )
          )
        )
      )
    )
    (setq ename (entnext ename))
  )
  (princ (strcat "\n--- Summary: " (itoa ent-with-xd)
                 " entities with XDATA (" (itoa app-total) " application runs) ---\n"))
  (princ)
)

;;; Command: attach sample EXAMPLE_META XDATA (1000, 1040, 1070) to (entlast)
;;; and print the inspected result. Suitable for headless scripts and MCP calls.
(defun c:XDATA_TAG_LAST (/ target)
  (setq target (entlast))
  (if (null target)
    (princ "\n[XDATA] Drawing has no entities yet; draw an object first.\n")
    (progn
      (if (xdata-attach target *xdata-demo-app* "reviewed-generic-tag" 1.25 42)
        (xdata-inspect-entity target)
      )
      (princ "\n")
    )
  )
  (princ)
)

;;; Command: remove sample EXAMPLE_META XDATA from (entlast).
(defun c:XDATA_CLEAR_LAST (/ target)
  (setq target (entlast))
  (if (null target)
    (princ "\n[XDATA] Drawing has no entities.\n")
    (progn
      (xdata-remove target *xdata-demo-app*)
      (princ "\n")
    )
  )
  (princ)
)

(princ "\nLoaded xdata_inspector.lsp (commands: XDATA_INSPECT, XDATA_TAG_LAST, XDATA_CLEAR_LAST).")
(princ)
