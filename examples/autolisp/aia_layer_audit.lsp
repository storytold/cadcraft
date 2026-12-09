;;; SPDX-License-Identifier: MIT OR Apache-2.0
;;;
;;; AIA / NCS Layer Naming & Curve Length Audit for CADCraft AutoLISP
;;;
;;; Walks the drawing's LAYER table and main entity list to:
;;;   1. Check layer names against basic AIA/NCS conventions:
;;;        D-XXXX or D-XXXX-XXXX
;;;      where D is a single ASCII discipline letter (A-Z) and each XXXX group
;;;      is a four-character uppercase alphanumeric major/minor code.
;;;      Standard system layers ("0" and "DEFPOINTS") are flagged separately.
;;;   2. Count total entities and curve entities per layer.
;;;   3. Sum exact curve lengths per layer via vlax-curve-getEndParam and
;;;      vlax-curve-getDistAtParam (lines, arcs, circles, 2D/3D polylines,
;;;      ellipses, and splines).
;;;
;;; Usage inside CADCraft:
;;;   (load "examples/autolisp/aia_layer_audit.lsp")
;;;   AIA_AUDIT
;;;
;;; Programmatic call (returns an association list of audit records):
;;;   (aia-audit-collect)

;;; Return T when every character in STR is an uppercase ASCII letter (A-Z)
;;; or digit (0-9).
(defun aia--alnum-p (str / idx len code ok)
  (setq len (strlen str)
        idx 1
        ok (> len 0))
  (while (and ok (<= idx len))
    (setq code (ascii (substr str idx 1)))
    (if (not (or (and (>= code 65) (<= code 90))
                 (and (>= code 48) (<= code 57))))
      (setq ok nil)
    )
    (setq idx (1+ idx))
  )
  ok
)

;;; Return T when STR is a single uppercase ASCII letter (A-Z).
(defun aia--discipline-p (str / code)
  (if (= (strlen str) 1)
    (progn
      (setq code (ascii str))
      (and (>= code 65) (<= code 90))
    )
    nil
  )
)

;;; Split STR on single-character delimiter DELIM into a list of substrings.
(defun aia--split (str delim / parts start idx len ch)
  (setq len (strlen str)
        start 1
        idx 1
        parts nil)
  (while (<= idx len)
    (setq ch (substr str idx 1))
    (if (= ch delim)
      (progn
        (setq parts (cons (substr str start (- idx start)) parts)
              start (1+ idx))
      )
    )
    (setq idx (1+ idx))
  )
  (setq parts (cons (substr str start (1+ (- len start))) parts))
  (reverse parts)
)

;;; Classify a layer name as:
;;;   "SYS"     - standard system layer ("0" or "DEFPOINTS")
;;;   "OK"      - matches basic AIA/NCS D-XXXX or D-XXXX-XXXX
;;;   "NON-AIA" - anything else
(defun aia-classify-layer (layer-name / upper parts n)
  (setq upper (strcase layer-name))
  (cond
    ((or (= upper "0") (= upper "DEFPOINTS"))
      "SYS")
    (T
      (setq parts (aia--split upper "-")
            n (length parts))
      (cond
        ((and (= n 2)
              (aia--discipline-p (car parts))
              (= (strlen (cadr parts)) 4)
              (aia--alnum-p (cadr parts)))
          "OK")
        ((and (= n 3)
              (aia--discipline-p (car parts))
              (= (strlen (cadr parts)) 4)
              (aia--alnum-p (cadr parts))
              (= (strlen (caddr parts)) 4)
              (aia--alnum-p (caddr parts)))
          "OK")
        (T "NON-AIA")
      )
    )
  )
)

;;; Return T if DXF entity type ETYPE is a supported curve type.
(defun aia--curve-type-p (etype)
  (if (member (strcase etype)
              '("LINE" "ARC" "CIRCLE" "LWPOLYLINE" "POLYLINE" "ELLIPSE" "SPLINE"))
    T
    nil
  )
)

;;; Compute exact curve length for ENAME using vlax-curve-getEndParam and
;;; vlax-curve-getDistAtParam. Returns a real length or nil when ENAME is not
;;; a measurable curve.
(defun aia--safe-curve-length (ename / end-param dist)
  (setq end-param (vl-catch-all-apply 'vlax-curve-getEndParam (list ename)))
  (if (or (vl-catch-all-error-p end-param) (not (numberp end-param)))
    nil
    (progn
      (setq dist (vl-catch-all-apply 'vlax-curve-getDistAtParam (list ename end-param)))
      (if (or (vl-catch-all-error-p dist) (not (numberp dist)))
        nil
        (float dist)
      )
    )
  )
)

;;; Upsert a layer record in STATS alist.
;;; Record shape: (layer-name status entity-count curve-count total-length)
(defun aia--update-layer-stat (stats layer-name add-ent add-curve add-len / entry updated)
  (setq entry (assoc layer-name stats))
  (if entry
    (progn
      (setq updated (list layer-name
                          (cadr entry)
                          (+ (caddr entry) add-ent)
                          (+ (cadddr entry) add-curve)
                          (+ (nth 4 entry) add-len)))
      (subst updated entry stats)
    )
    (cons (list layer-name
                (aia-classify-layer layer-name)
                add-ent
                add-curve
                (float add-len))
          stats)
  )
)

;;; Right-pad STR with spaces to WIDTH characters (no truncation).
(defun aia--pad-right (str width / out)
  (setq out str)
  (while (< (strlen out) width)
    (setq out (strcat out " "))
  )
  out
)

;;; Left-pad STR with spaces to WIDTH characters (no truncation).
(defun aia--pad-left (str width / out)
  (setq out str)
  (while (< (strlen out) width)
    (setq out (strcat " " out))
  )
  out
)

;;; Walk the LAYER table and all main entities, returning a sorted list of
;;; records: ((layer-name status entity-count curve-count total-length) ...)
(defun aia-audit-collect (/ stats tbl-rec lname ename edata etype clen names sorted)
  (setq stats nil)

  ;; Step 1: seed every defined layer from the LAYER symbol table so empty
  ;; layers are also audited for AIA/NCS naming compliance.
  (setq tbl-rec (tblnext "LAYER" T))
  (while tbl-rec
    (setq lname (cdr (assoc 2 tbl-rec)))
    (if lname
      (setq stats (aia--update-layer-stat stats lname 0 0 0.0))
    )
    (setq tbl-rec (tblnext "LAYER"))
  )

  ;; Step 2: iterate over drawing entities using entnext/entget.
  ;; Skip ATTRIB and SEQEND sub-records attached to INSERT references.
  (setq ename (entnext))
  (while ename
    (setq edata (entget ename))
    (if edata
      (progn
        (setq etype (cdr (assoc 0 edata))
              lname (cdr (assoc 8 edata)))
        (if (and etype
                 lname
                 (not (member (strcase etype) '("ATTRIB" "SEQEND"))))
          (if (aia--curve-type-p etype)
            (progn
              (setq clen (aia--safe-curve-length ename))
              (if clen
                (setq stats (aia--update-layer-stat stats lname 1 1 clen))
                (setq stats (aia--update-layer-stat stats lname 1 0 0.0))
              )
            )
            (setq stats (aia--update-layer-stat stats lname 1 0 0.0))
          )
        )
      )
    )
    (setq ename (entnext ename))
  )

  ;; Step 3: sort records alphabetically by layer name.
  (setq names (acad_strlsort (mapcar 'car stats))
        sorted nil)
  (foreach lname names
    (setq sorted (cons (assoc lname stats) sorted))
  )
  (reverse sorted)
)

;;; Print a formatted AIA/NCS layer audit report to the command line.
(defun c:AIA_AUDIT (/ records ok-cnt sys-cnt bad-cnt tot-ents tot-curves tot-len
                      rec lname status ecnt ccnt clen)
  (setq records (aia-audit-collect)
        ok-cnt 0
        sys-cnt 0
        bad-cnt 0
        tot-ents 0
        tot-curves 0
        tot-len 0.0)

  (princ "\n=== AIA/NCS Layer & Curve Length Audit ===")
  (princ (strcat "\n"
                 (aia--pad-right "LAYER" 24) " "
                 (aia--pad-right "STATUS" 8) " "
                 (aia--pad-left "ENTITIES" 9) " "
                 (aia--pad-left "CURVES" 8) " "
                 (aia--pad-left "CURVE_LENGTH" 14)))
  (princ "\n-------------------------------------------------------------------")

  (foreach rec records
    (setq lname (car rec)
          status (cadr rec)
          ecnt (caddr rec)
          ccnt (cadddr rec)
          clen (nth 4 rec))
    (cond
      ((= status "OK") (setq ok-cnt (1+ ok-cnt)))
      ((= status "SYS") (setq sys-cnt (1+ sys-cnt)))
      (T (setq bad-cnt (1+ bad-cnt)))
    )
    (setq tot-ents (+ tot-ents ecnt)
          tot-curves (+ tot-curves ccnt)
          tot-len (+ tot-len clen))
    (princ (strcat "\n"
                   (aia--pad-right lname 24) " "
                   (aia--pad-right status 8) " "
                   (aia--pad-left (itoa ecnt) 9) " "
                   (aia--pad-left (itoa ccnt) 8) " "
                   (aia--pad-left (rtos clen 2 3) 14)))
  )

  (princ "\n-------------------------------------------------------------------")
  (princ (strcat "\nLayers: " (itoa (length records))
                 " (OK: " (itoa ok-cnt)
                 ", SYS: " (itoa sys-cnt)
                 ", NON-AIA: " (itoa bad-cnt) ")"))
  (princ (strcat "\nEntities: " (itoa tot-ents)
                 " | Curves: " (itoa tot-curves)
                 " | Total curve length: " (rtos tot-len 2 3)))
  (princ "\n")
  (princ)
)

(princ "\nLoaded aia_layer_audit.lsp (command: AIA_AUDIT).")
(princ)
