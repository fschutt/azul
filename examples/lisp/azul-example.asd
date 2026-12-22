(asdf:defsystem #:azul-example
  :description     "Hello-world example using the Azul Common Lisp bindings"
  :author          "Azul contributors"
  :license         "MIT"
  :version         "0.1.0"
  :depends-on      (#:azul #:cffi #:babel)
  :serial          t
  :components ((:file "hello-world")))
