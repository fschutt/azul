/* The machine part of libffi for WASIX, in place of src/wasm/ffi.c of the release, which is JavaScript for Emscripten.

   The runtime calls a function whose type is known only now (wasix_call_dynamic) and makes functions of a wanted type (wasix_closure_prepare).
   Both take the values packed one after the other. What is left to do here is the C calling convention of wasm32
   (WebAssembly/tool-conventions, BasicCABI.md):
   - an integer of up to 32 bits and a pointer is an i32, one of 64 bits an i64; float is an f32, double an f64; long double is two i64;
   - a struct with one element is that element, an empty one is nothing, any other one is a pointer to a copy;
   - a result that is a long double or a struct with more than one element is written to a place that the first argument points to;
   - the arguments behind the `...` lie in memory, and one pointer to them is passed. */
#include <ffi.h>
#include <ffi_common.h>
#include <alloca.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <wasix/call_dynamic.h>
#include <wasix/closure.h>

#define VARIADIC 1

/* The type that is passed for a type: the element of a struct that has only one. ctypes describes a struct of more than 16 bytes as one pointer. */
static ffi_type *
passed_as(ffi_type *type)
{
  ffi_type *t = type;
  while (t->type == FFI_TYPE_STRUCT)
    {
      if (t->elements[0] == NULL)
        return &ffi_type_void;
      if (t->elements[1] != NULL || t->size > 16 || t->elements[0]->size != t->size)
        return type;
      t = t->elements[0];
    }
  return t;
}

static int
result_in_memory(ffi_type *t)
{
  return t->type == FFI_TYPE_STRUCT || t->type == FFI_TYPE_LONGDOUBLE;
}

/* The wasm type of a value of this type; a struct is a pointer. */
static wasix_value_type_t
wasm_type(ffi_type *t)
{
  switch (t->type)
    {
    case FFI_TYPE_FLOAT:
      return WASIX_VALUE_TYPE_F32;
    case FFI_TYPE_DOUBLE:
      return WASIX_VALUE_TYPE_F64;
    case FFI_TYPE_UINT64:
    case FFI_TYPE_SINT64:
    case FFI_TYPE_LONGDOUBLE:
      return WASIX_VALUE_TYPE_I64;
    default:
      return WASIX_VALUE_TYPE_I32;
    }
}

static size_t
passed_size(ffi_type *t)
{
  switch (t->type)
    {
    case FFI_TYPE_VOID:
      return 0;
    case FFI_TYPE_LONGDOUBLE:
      return 16;
    case FFI_TYPE_DOUBLE:
    case FFI_TYPE_UINT64:
    case FFI_TYPE_SINT64:
      return 8;
    default:
      return 4;
    }
}

/* Writes the value at `from`, small integers widened to 32 bits. */
static void
widen(void *to, const void *from, ffi_type *t)
{
  int32_t i;
  switch (t->type)
    {
    case FFI_TYPE_UINT8: i = *(const uint8_t *)from; break;
    case FFI_TYPE_SINT8: i = *(const int8_t *)from; break;
    case FFI_TYPE_UINT16: i = *(const uint16_t *)from; break;
    case FFI_TYPE_SINT16: i = *(const int16_t *)from; break;
    default:
      memcpy(to, from, passed_size(t));
      return;
    }
  memcpy(to, &i, sizeof i);
}

ffi_status FFI_HIDDEN
ffi_prep_cif_machdep(ffi_cif *cif)
{
  if (cif->abi != FFI_WASM32)
    return FFI_BAD_ABI;
  if (!(cif->flags & VARIADIC))
    cif->nfixedargs = cif->nargs;
  if (cif->rtype->type == FFI_TYPE_COMPLEX)
    return FFI_BAD_TYPEDEF;
  for (unsigned i = 0; i < cif->nargs; i++)
    if (cif->arg_types[i]->type == FFI_TYPE_COMPLEX)
      return FFI_BAD_TYPEDEF;
  return FFI_OK;
}

ffi_status FFI_HIDDEN
ffi_prep_cif_machdep_var(ffi_cif *cif, unsigned nfixedargs, unsigned ntotalargs)
{
  (void)ntotalargs;
  cif->flags |= VARIADIC;
  cif->nfixedargs = nfixedargs;
  return FFI_OK;
}

void
ffi_call(ffi_cif *cif, void (*fn)(void), void *rvalue, void **avalue)
{
  /* 16 bytes for each argument, for the place of the result, and for the pointer to the variadic ones */
  char *values = alloca(16 * (cif->nargs + 2)), *end = values;
  char *variadic = NULL, *place = NULL;
  ffi_type *rtype = passed_as(cif->rtype);
  int in_memory = result_in_memory(rtype);

  if (in_memory)
    {
      if (rvalue == NULL)
        rvalue = alloca(cif->rtype->size);
      memcpy(end, &rvalue, sizeof rvalue);
      end += sizeof rvalue;
    }
  if (cif->flags & VARIADIC)
    {
      variadic = alloca(16 * (cif->nargs - cif->nfixedargs) + 16);
      variadic = place = (char *)FFI_ALIGN(variadic, 16);
    }
  for (unsigned i = 0; i < cif->nargs; i++)
    {
      ffi_type *t = passed_as(cif->arg_types[i]);
      size_t size = passed_size(t);
      const void *value = avalue[i];
      if (size == 0)
        continue;
      if (t->type == FFI_TYPE_STRUCT)
        {
          char *copy = alloca(t->size + t->alignment);
          copy = (char *)FFI_ALIGN(copy, t->alignment);
          memcpy(copy, value, t->size);
          value = memcpy(alloca(sizeof copy), &copy, sizeof copy);
        }
      if (i >= cif->nfixedargs)
        {
          place = (char *)FFI_ALIGN(place, size);
          widen(place, value, t);
          place += size;
          continue;
        }
      widen(end, value, t);
      end += size;
    }
  if (cif->flags & VARIADIC)
    {
      memcpy(end, &variadic, sizeof variadic);
      end += sizeof variadic;
    }

  /* A number of arguments that is not the function's own is let pass, as on other machines. */
  uint64_t result = 0;
  if (wasix_call_dynamic((wasix_function_pointer_t)fn, values, end - values, &result, in_memory ? 0 : passed_size(rtype), false) != 0)
    abort();
  if (!in_memory && rvalue != NULL)
    /* an integer fills an ffi_arg, but not the room of a small struct */
    memcpy(rvalue, &result, cif->rtype->type == FFI_TYPE_STRUCT ? cif->rtype->size : passed_size(rtype));
}

/* What a closure's function calls: the arguments packed, the place for the packed result, the closure. */
static void
closure_called(uint8_t *values, uint8_t *results, void *data)
{
  ffi_closure *closure = data;
  ffi_cif *cif = closure->cif;
  void **avalue = alloca(cif->nargs * sizeof *avalue + 1);
  char *slot = alloca(16 * cif->nargs + 16);
  uint64_t result[2] = {0, 0};
  void *rvalue = result;
  ffi_type *rtype = passed_as(cif->rtype);

  slot = (char *)FFI_ALIGN(slot, 16);
  if (result_in_memory(rtype))
    {
      memcpy(&rvalue, values, sizeof rvalue);
      values += sizeof rvalue;
    }
  for (unsigned i = 0; i < cif->nargs; i++, slot += 16)
    {
      ffi_type *t = passed_as(cif->arg_types[i]);
      avalue[i] = memcpy(slot, values, passed_size(t));
      if (t->type == FFI_TYPE_STRUCT)
        memcpy(&avalue[i], slot, sizeof avalue[i]);
      values += passed_size(t);
    }
  closure->fun(cif, rvalue, avalue, closure->user_data);
  if (rvalue == result)
    memcpy(results, result, passed_size(rtype));
}

void *
ffi_closure_alloc(size_t size, void **code)
{
  ffi_closure *closure = malloc(size);
  if (closure == NULL)
    return NULL;
  if (wasix_closure_allocate((wasix_function_pointer_t *)&closure->ftramp) != 0)
    {
      free(closure);
      return NULL;
    }
  *code = closure->ftramp;
  return closure;
}

void
ffi_closure_free(void *memory)
{
  ffi_closure *closure = memory;
  wasix_closure_free((wasix_function_pointer_t)closure->ftramp);
  free(closure);
}

ffi_status
ffi_prep_closure_loc(ffi_closure *closure, ffi_cif *cif, void (*fun)(ffi_cif *, void *, void **, void *), void *user_data, void *codeloc)
{
  if (cif->abi != FFI_WASM32 || (cif->flags & VARIADIC))
    return FFI_BAD_ABI;
  wasix_value_type_t *types = alloca((2 * cif->nargs + 1) * sizeof *types);
  size_t n = 0;
  ffi_type *rtype = passed_as(cif->rtype);
  if (result_in_memory(rtype))
    types[n++] = WASIX_VALUE_TYPE_I32;
  for (unsigned i = 0; i < cif->nargs; i++)
    {
      ffi_type *t = passed_as(cif->arg_types[i]);
      if (passed_size(t) == 0)
        continue;
      types[n++] = wasm_type(t);
      if (t->type == FFI_TYPE_LONGDOUBLE)
        types[n++] = WASIX_VALUE_TYPE_I64;
    }
  wasix_value_type_t result = wasm_type(rtype);
  size_t results = result_in_memory(rtype) || passed_size(rtype) == 0 ? 0 : 1;
  closure->cif = cif;
  closure->fun = fun;
  closure->user_data = user_data;
  if (wasix_closure_prepare((wasix_function_pointer_t)closure_called, (wasix_function_pointer_t)codeloc, types, n, &result, results, closure) != 0)
    return FFI_BAD_ABI;
  return FFI_OK;
}
