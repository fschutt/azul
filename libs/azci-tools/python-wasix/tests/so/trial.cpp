// An extension module as wheels have them: functions of one, two and three parameters behind one type, a getter and a setter, an error thrown in C++.
#include <Python.h>
#include <stdexcept>

static PyObject *noargs(PyObject *self) { return PyUnicode_FromString("noargs"); }
static PyObject *one(PyObject *self, PyObject *n) { return PyNumber_Add(n, n); }
static PyObject *many(PyObject *self, PyObject *args, PyObject *names) {
  static const char *known[] = {"a", "b", "c", nullptr};
  int a, b, c;
  if (!PyArg_ParseTupleAndKeywords(args, names, "iii", (char **)known, &a, &b, &c)) return nullptr;
  return PyLong_FromLong(a + b + c);
}
static PyObject *throws(PyObject *self) {
  try { throw std::invalid_argument("from C++"); }
  catch (const std::exception &e) { PyErr_SetString(PyExc_ValueError, e.what()); return nullptr; }
}

struct Thing { PyObject_HEAD int value; };
static PyObject *get(Thing *self) { return PyLong_FromLong(self->value); } // no closure parameter: the cast below is the common fault
static int set(Thing *self, PyObject *to) { self->value = (int)PyLong_AsLong(to); return PyErr_Occurred() ? -1 : 0; }
static PyObject *read_value(Thing *self) { return get(self); }
static PyGetSetDef fields[] = {{"value", (getter)(void *)get, (setter)(void *)set, nullptr, nullptr}, {}};
static PyMethodDef methods[] = {{"read", (PyCFunction)(void *)read_value, METH_NOARGS, nullptr}, {}};
static PyType_Slot slots[] = {{Py_tp_getset, fields}, {Py_tp_methods, methods}, {0, nullptr}};
static PyType_Spec thing = {"trial.Thing", sizeof(Thing), 0, Py_TPFLAGS_DEFAULT, slots};

static PyMethodDef functions[] = {
  {"noargs", (PyCFunction)(void *)noargs, METH_NOARGS, nullptr}, {"one", one, METH_O, nullptr}, {"many", (PyCFunction)(void *)many, METH_VARARGS | METH_KEYWORDS, nullptr},
  {"throws", (PyCFunction)(void *)throws, METH_NOARGS, nullptr}, {}};
static PyModuleDef module = {PyModuleDef_HEAD_INIT, "trial", nullptr, -1, functions};
PyMODINIT_FUNC PyInit_trial(void) {
  PyObject *m = PyModule_Create(&module);
  if (m && PyModule_AddObject(m, "Thing", PyType_FromSpec(&thing)) < 0) return nullptr;
  return m;
}
