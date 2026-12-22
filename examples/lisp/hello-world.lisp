(defpackage #:azul-hello
  (:use #:cl)
  (:export #:run-app))

(in-package #:azul-hello)

(defstruct model (counter 5))

(defun az-str (s)
  (let* ((bytes (babel:string-to-octets s :encoding :utf-8))
         (len (length bytes)))
    (cffi:with-foreign-object (buf :uint8 (max len 1))
      (dotimes (i len) (setf (cffi:mem-aref buf :uint8 i) (aref bytes i)))
      (azul:az-string-from-utf8 buf len))))

(defun on-click (data info)
  (declare (ignore info))
  (incf (model-counter (azul:refany-get data)))
  1)

(defun layout (data info)
  (declare (ignore info))
  (let* ((model (azul:refany-get data))
         (label (azul:dom-with-css
                 (azul:make-dom-create-p-with-text (az-str (princ-to-string (model-counter model))))
                 (az-str "font-size: 32px; margin: 0;")))
         (button (azul:button-with-on-click
                  (azul:make-button-create (az-str "Increase counter"))
                  (azul:refany-create model) #'on-click)))
    (azul:dom-with-child
     (azul:dom-with-child (azul:make-dom-create-body) label)
     (azul:button-dom button))))

(defun run-app ()
  (azul:app-run
   (azul:make-app-create (azul:refany-create (make-model)) (azul:make-app-config-create))
   (azul:make-window-create-options-create #'layout)))
