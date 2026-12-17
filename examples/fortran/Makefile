ifeq ($(origin FC),default)
FC      = gfortran
endif
FFLAGS  ?= -O2 -std=f2008 -ffree-line-length-none -fimplicit-none
AZUL_FFLAGS ?= -O0 -std=f2008 -ffree-line-length-none -fimplicit-none
LIBDIR  ?= .
ifeq ($(LIBDIR),.)
ifeq ($(shell uname -s),Darwin)
RPATH   := @executable_path
else
RPATH   := '$$ORIGIN'
endif
else
RPATH   := $(LIBDIR)
endif
LDFLAGS ?= -L$(LIBDIR) -Wl,-rpath,$(RPATH)
LIBS    ?= -lazul

EXE     := hello_world
EXAMPLES := hello_world widgets opengl infinity async xhtml calc

AZUL_OBJS := azul_types_vec.o azul_types_option.o azul_types_css.o azul_types_widgets.o \
    azul_types_window.o azul_types_dom.o azul_types_callbacks.o azul_types_dom_2.o \
    azul_types_widgets_2.o azul_types_svg.o azul_types_misc.o azul_types_storage.o \
    azul_types_error.o azul_types_gl.o azul_types_speech.o azul_types_app.o \
    azul_types_dialog.o azul_types_image.o azul_types_shells.o azul_types_audio.o \
    azul_types_task.o azul_types_gesture.o azul_types_pdf.o azul_types_callbacks_2.o \
    azul_types_css_2.o azul_types_video.o azul_types_widgets_3.o azul_types_window_2.o \
    azul_types_font.o azul_types_sensor.o azul_types_time.o azul_types_tray.o \
    azul_types_widgets_4.o azul_types_dom_3.o azul_types_text.o azul_types_str.o \
    azul_types_widgets_5.o azul_types_css_3.o azul_types_callbacks_3.o azul_types_dom_4.o \
    azul_types_widgets_6.o azul_types_error_2.o azul_types_storage_2.o azul_types_xml.o \
    azul_types_css_4.o azul_types_error_3.o azul_types_file.o azul_types_dialog_2.o \
    azul_types_shells_2.o azul_types_window_3.o azul_types_dom_5.o azul_types_component.o \
    azul_types_css_5.o azul_types_widgets_7.o azul_types_db.o azul_types_fluent.o \
    azul_types_gl_2.o azul_types_http.o azul_types_pdf_2.o azul_types_svg_2.o \
    azul_types_font_2.o azul_types_notification.o azul_types_app_2.o azul_types_speech_2.o \
    azul_types_css_6.o azul_types_dom_6.o azul_types_widgets_8.o azul_types_shells_3.o \
    azul_types_gamepad.o azul_types_json.o azul_types_component_2.o azul_types.o \
    azul_ffi_app.o azul_ffi_audio.o azul_ffi_biometric.o azul_ffi_callbacks.o \
    azul_ffi_camera.o azul_ffi_component.o azul_ffi_css.o azul_ffi_db.o \
    azul_ffi_dialog.o azul_ffi_dom.o azul_ffi_error.o azul_ffi_file.o \
    azul_ffi_fluent.o azul_ffi_fmt.o azul_ffi_font.o azul_ffi_gamepad.o \
    azul_ffi_gesture.o azul_ffi_gl.o azul_ffi_http.o azul_ffi_icu.o \
    azul_ffi_image.o azul_ffi_iroh.o azul_ffi_json.o azul_ffi_menu.o \
    azul_ffi_misc.o azul_ffi_notification.o azul_ffi_option.o azul_ffi_pdf.o \
    azul_ffi_screen.o azul_ffi_sensor.o azul_ffi_shells.o azul_ffi_speech.o \
    azul_ffi_storage.o azul_ffi_str.o azul_ffi_svg.o azul_ffi_task.o \
    azul_ffi_text.o azul_ffi_time.o azul_ffi_tray.o azul_ffi_url.o \
    azul_ffi_uuid.o azul_ffi_vec.o azul_ffi_video.o azul_ffi_webtransport.o \
    azul_ffi_widgets.o azul_ffi_window.o azul_ffi_xml.o azul_ffi_zip.o \
    azul_ffi.o azul_api.o azul_app.o azul_audio.o \
    azul_biometric.o azul_callbacks.o azul_camera.o azul_component.o \
    azul_css.o azul_db.o azul_dialog.o azul_dom.o \
    azul_error.o azul_file.o azul_fluent.o azul_fmt.o \
    azul_font.o azul_gamepad.o azul_gesture.o azul_gl.o \
    azul_http.o azul_icu.o azul_image.o azul_iroh.o \
    azul_json.o azul_menu.o azul_misc.o azul_notification.o \
    azul_option.o azul_pdf.o azul_screen.o azul_sensor.o \
    azul_shells.o azul_speech.o azul_storage.o azul_str.o \
    azul_svg.o azul_task.o azul_text.o azul_time.o \
    azul_tray.o azul_url.o azul_uuid.o azul_vec.o \
    azul_video.o azul_webtransport.o azul_widgets.o azul_window.o \
    azul_xml.o azul_zip.o azul.o

all: $(EXE)

%.o: %.f90
	$(FC) $(AZUL_FFLAGS) -c $<

azul_types_vec.o: azul_types_vec.f90
azul_types_option.o: azul_types_option.f90 azul_types_vec.o
azul_types_css.o: azul_types_css.f90 azul_types_option.o
azul_types_widgets.o: azul_types_widgets.f90 azul_types_vec.o azul_types_option.o azul_types_css.o
azul_types_window.o: azul_types_window.f90 azul_types_vec.o azul_types_css.o
azul_types_dom.o: azul_types_dom.f90 azul_types_vec.o azul_types_css.o azul_types_window.o
azul_types_callbacks.o: azul_types_callbacks.f90 azul_types_css.o azul_types_widgets.o azul_types_window.o azul_types_dom.o
azul_types_dom_2.o: azul_types_dom_2.f90 azul_types_callbacks.o
azul_types_widgets_2.o: azul_types_widgets_2.f90 azul_types_widgets.o azul_types_callbacks.o azul_types_dom_2.o
azul_types_svg.o: azul_types_svg.f90 azul_types_vec.o azul_types_css.o
azul_types_misc.o: azul_types_misc.f90 azul_types_vec.o azul_types_css.o azul_types_dom.o
azul_types_storage.o: azul_types_storage.f90 azul_types_vec.o
azul_types_error.o: azul_types_error.f90 azul_types_vec.o azul_types_css.o
azul_types_gl.o: azul_types_gl.f90 azul_types_vec.o
azul_types_speech.o: azul_types_speech.f90
azul_types_app.o: azul_types_app.f90 azul_types_option.o azul_types_css.o azul_types_window.o azul_types_dom.o azul_types_callbacks.o
azul_types_dialog.o: azul_types_dialog.f90 azul_types_css.o
azul_types_image.o: azul_types_image.f90 azul_types_vec.o azul_types_option.o azul_types_css.o azul_types_svg.o
azul_types_shells.o: azul_types_shells.f90 azul_types_css.o azul_types_callbacks.o azul_types_dom_2.o azul_types_app.o
azul_types_audio.o: azul_types_audio.f90 azul_types_vec.o
azul_types_task.o: azul_types_task.f90 azul_types_callbacks.o
azul_types_gesture.o: azul_types_gesture.f90 azul_types_css.o
azul_types_pdf.o: azul_types_pdf.f90 azul_types_dom.o
azul_types_callbacks_2.o: azul_types_callbacks_2.f90 azul_types_css.o azul_types_window.o azul_types_callbacks.o azul_types_dom_2.o azul_types_svg.o azul_types_image.o azul_types_shells.o azul_types_audio.o azul_types_task.o azul_types_gesture.o
azul_types_css_2.o: azul_types_css_2.f90 azul_types_css.o azul_types_dom.o azul_types_svg.o azul_types_error.o azul_types_image.o
azul_types_video.o: azul_types_video.f90 azul_types_vec.o azul_types_css.o azul_types_callbacks.o azul_types_svg.o azul_types_image.o azul_types_callbacks_2.o
azul_types_widgets_3.o: azul_types_widgets_3.f90 azul_types_option.o azul_types_widgets.o azul_types_callbacks.o azul_types_svg.o azul_types_error.o azul_types_app.o azul_types_image.o azul_types_audio.o azul_types_video.o
azul_types_window_2.o: azul_types_window_2.f90 azul_types_css.o azul_types_window.o azul_types_dom.o azul_types_callbacks.o azul_types_svg.o azul_types_misc.o
azul_types_font.o: azul_types_font.f90 azul_types_vec.o azul_types_option.o azul_types_callbacks.o
azul_types_sensor.o: azul_types_sensor.f90
azul_types_time.o: azul_types_time.f90 azul_types_callbacks.o
azul_types_tray.o: azul_types_tray.f90 azul_types_vec.o azul_types_window.o
azul_types_widgets_4.o: azul_types_widgets_4.f90 azul_types_css.o azul_types_window.o azul_types_dom.o azul_types_callbacks.o azul_types_image.o azul_types_callbacks_2.o azul_types_video.o azul_types_widgets_3.o azul_types_time.o
azul_types_dom_3.o: azul_types_dom_3.f90 azul_types_dom.o azul_types_callbacks.o azul_types_dom_2.o azul_types_error.o azul_types_image.o azul_types_css_2.o azul_types_video.o azul_types_window_2.o azul_types_widgets_4.o
azul_types_text.o: azul_types_text.f90 azul_types_option.o azul_types_css.o azul_types_widgets.o azul_types_callbacks.o azul_types_gl.o azul_types_app.o azul_types_image.o azul_types_task.o azul_types_video.o azul_types_widgets_4.o azul_types_dom_3.o
azul_types_str.o: azul_types_str.f90 azul_types_vec.o azul_types_css.o azul_types_widgets_4.o
azul_types_widgets_5.o: azul_types_widgets_5.f90 azul_types_vec.o azul_types_option.o azul_types_css.o azul_types_widgets.o azul_types_callbacks.o azul_types_widgets_2.o azul_types_app.o azul_types_image.o azul_types_task.o azul_types_widgets_3.o azul_types_widgets_4.o azul_types_dom_3.o azul_types_text.o azul_types_str.o
azul_types_css_3.o: azul_types_css_3.f90 azul_types_option.o azul_types_css.o azul_types_widgets.o azul_types_window.o azul_types_dom.o azul_types_callbacks.o azul_types_svg.o azul_types_error.o azul_types_font.o azul_types_time.o azul_types_widgets_4.o azul_types_dom_3.o azul_types_str.o
azul_types_callbacks_3.o: azul_types_callbacks_3.f90 azul_types_widgets.o azul_types_callbacks.o azul_types_widgets_2.o azul_types_str.o azul_types_widgets_5.o
azul_types_dom_4.o: azul_types_dom_4.f90 azul_types_option.o azul_types_css.o azul_types_window.o azul_types_dom.o azul_types_callbacks.o azul_types_error.o azul_types_image.o azul_types_css_2.o azul_types_window_2.o azul_types_time.o azul_types_dom_3.o azul_types_str.o azul_types_css_3.o azul_types_callbacks_3.o
azul_types_widgets_6.o: azul_types_widgets_6.f90 azul_types_option.o azul_types_css.o azul_types_widgets.o azul_types_callbacks.o azul_types_widgets_2.o azul_types_task.o azul_types_str.o azul_types_widgets_5.o azul_types_css_3.o azul_types_dom_4.o
azul_types_error_2.o: azul_types_error_2.f90 azul_types_vec.o azul_types_css.o azul_types_callbacks.o azul_types_svg.o azul_types_storage.o azul_types_error.o azul_types_app.o azul_types_widgets_3.o azul_types_widgets_4.o azul_types_dom_3.o azul_types_str.o
azul_types_storage_2.o: azul_types_storage_2.f90 azul_types_vec.o azul_types_option.o azul_types_callbacks.o azul_types_storage.o azul_types_str.o azul_types_error_2.o
azul_types_xml.o: azul_types_xml.f90 azul_types_error.o azul_types_str.o azul_types_css_3.o azul_types_dom_4.o azul_types_error_2.o
azul_types_css_4.o: azul_types_css_4.f90 azul_types_css.o azul_types_window.o azul_types_error.o azul_types_widgets_4.o azul_types_dom_3.o azul_types_text.o azul_types_str.o azul_types_css_3.o azul_types_dom_4.o azul_types_error_2.o azul_types_xml.o
azul_types_error_3.o: azul_types_error_3.f90 azul_types_error_2.o azul_types_storage_2.o
azul_types_file.o: azul_types_file.f90 azul_types_option.o azul_types_css.o azul_types_widgets_3.o azul_types_str.o azul_types_error_2.o
azul_types_dialog_2.o: azul_types_dialog_2.f90 azul_types_option.o azul_types_dom.o azul_types_svg.o azul_types_dialog.o azul_types_str.o azul_types_file.o
azul_types_shells_2.o: azul_types_shells_2.f90 azul_types_option.o azul_types_css.o azul_types_widgets.o azul_types_callbacks.o azul_types_widgets_2.o azul_types_shells.o azul_types_str.o azul_types_widgets_5.o azul_types_dom_4.o
azul_types_window_3.o: azul_types_window_3.f90 azul_types_vec.o azul_types_option.o azul_types_css.o azul_types_window.o azul_types_dom.o azul_types_callbacks.o azul_types_image.o azul_types_audio.o azul_types_time.o azul_types_widgets_4.o azul_types_str.o azul_types_css_3.o azul_types_dom_4.o azul_types_error_2.o azul_types_css_4.o azul_types_file.o azul_types_shells_2.o
azul_types_dom_5.o: azul_types_dom_5.f90 azul_types_dom.o azul_types_callbacks.o azul_types_str.o azul_types_dom_4.o azul_types_error_2.o azul_types_xml.o azul_types_window_3.o
azul_types_component.o: azul_types_component.f90 azul_types_css.o azul_types_widgets_4.o azul_types_str.o
azul_types_css_5.o: azul_types_css_5.f90 azul_types_css.o azul_types_dom.o azul_types_css_2.o azul_types_str.o azul_types_css_3.o azul_types_xml.o azul_types_css_4.o azul_types_file.o azul_types_window_3.o
azul_types_widgets_7.o: azul_types_widgets_7.f90 azul_types_css.o azul_types_widgets.o azul_types_widgets_2.o azul_types_image.o azul_types_widgets_4.o azul_types_str.o azul_types_widgets_5.o azul_types_widgets_6.o azul_types_css_5.o
azul_types_db.o: azul_types_db.f90 azul_types_vec.o azul_types_widgets_4.o azul_types_str.o azul_types_error_2.o
azul_types_fluent.o: azul_types_fluent.f90 azul_types_str.o azul_types_error_2.o
azul_types_gl_2.o: azul_types_gl_2.f90 azul_types_gl.o azul_types_text.o azul_types_str.o azul_types_css_4.o
azul_types_http.o: azul_types_http.f90 azul_types_vec.o azul_types_misc.o azul_types_dom_3.o azul_types_str.o azul_types_error_2.o
azul_types_pdf_2.o: azul_types_pdf_2.f90 azul_types_css.o azul_types_callbacks.o azul_types_svg.o azul_types_pdf.o azul_types_str.o
azul_types_svg_2.o: azul_types_svg_2.f90 azul_types_vec.o azul_types_css.o azul_types_dom.o azul_types_callbacks.o azul_types_misc.o azul_types_image.o azul_types_video.o azul_types_font.o azul_types_widgets_4.o azul_types_str.o azul_types_dom_4.o azul_types_window_3.o azul_types_db.o azul_types_gl_2.o azul_types_http.o
azul_types_font_2.o: azul_types_font_2.f90 azul_types_vec.o azul_types_css_2.o azul_types_str.o azul_types_http.o
azul_types_notification.o: azul_types_notification.f90 azul_types_option.o azul_types_dom_3.o azul_types_str.o
azul_types_app_2.o: azul_types_app_2.f90 azul_types_callbacks.o azul_types_dom_2.o azul_types_app.o azul_types_str.o azul_types_error_2.o
azul_types_speech_2.o: azul_types_speech_2.f90 azul_types_speech.o azul_types_str.o azul_types_css_3.o azul_types_error_2.o azul_types_xml.o azul_types_css_4.o azul_types_window_3.o azul_types_dom_5.o azul_types_css_5.o azul_types_http.o
azul_types_css_6.o: azul_types_css_6.f90 azul_types_css_3.o azul_types_css_5.o azul_types_svg_2.o
azul_types_dom_6.o: azul_types_dom_6.f90 azul_types_css.o azul_types_dom.o azul_types_dom_3.o azul_types_dom_4.o azul_types_css_6.o
azul_types_widgets_8.o: azul_types_widgets_8.f90 azul_types_vec.o azul_types_option.o azul_types_css.o azul_types_widgets.o azul_types_callbacks.o azul_types_widgets_2.o azul_types_misc.o azul_types_image.o azul_types_widgets_3.o azul_types_widgets_4.o azul_types_str.o azul_types_widgets_5.o azul_types_widgets_6.o azul_types_css_5.o azul_types_widgets_7.o azul_types_svg_2.o azul_types_dom_6.o
azul_types_shells_3.o: azul_types_shells_3.f90 azul_types_css.o azul_types_widgets.o azul_types_dom.o azul_types_callbacks.o azul_types_widgets_2.o azul_types_svg.o azul_types_misc.o azul_types_error.o azul_types_shells.o azul_types_callbacks_2.o azul_types_css_2.o azul_types_time.o azul_types_text.o azul_types_str.o azul_types_shells_2.o azul_types_window_3.o azul_types_dom_5.o azul_types_css_5.o azul_types_dom_6.o
azul_types_gamepad.o: azul_types_gamepad.f90 azul_types_vec.o azul_types_gesture.o azul_types_str.o azul_types_speech_2.o azul_types_shells_3.o
azul_types_json.o: azul_types_json.f90 azul_types_vec.o azul_types_option.o azul_types_css.o azul_types_widgets.o azul_types_window.o azul_types_dom.o azul_types_callbacks.o azul_types_dom_2.o azul_types_error.o azul_types_app.o azul_types_audio.o azul_types_css_2.o azul_types_window_2.o azul_types_time.o azul_types_tray.o azul_types_widgets_4.o azul_types_dom_3.o azul_types_text.o azul_types_str.o azul_types_widgets_6.o azul_types_error_2.o azul_types_xml.o azul_types_window_3.o azul_types_speech_2.o azul_types_dom_6.o azul_types_widgets_8.o azul_types_shells_3.o
azul_types_component_2.o: azul_types_component_2.f90 azul_types_css.o azul_types_window.o azul_types_dom.o azul_types_callbacks.o azul_types_app.o azul_types_image.o azul_types_widgets_4.o azul_types_dom_3.o azul_types_str.o azul_types_css_3.o azul_types_callbacks_3.o azul_types_window_3.o azul_types_component.o azul_types_css_5.o azul_types_http.o azul_types_font_2.o azul_types_app_2.o azul_types_gamepad.o azul_types_json.o
azul_types.o: azul_types.f90 azul_types_vec.o azul_types_option.o azul_types_css.o azul_types_widgets.o azul_types_window.o azul_types_dom.o azul_types_callbacks.o azul_types_dom_2.o azul_types_widgets_2.o azul_types_svg.o azul_types_misc.o azul_types_storage.o azul_types_error.o azul_types_gl.o azul_types_speech.o azul_types_app.o azul_types_dialog.o azul_types_image.o azul_types_shells.o azul_types_audio.o azul_types_task.o azul_types_gesture.o azul_types_pdf.o azul_types_callbacks_2.o azul_types_css_2.o azul_types_video.o azul_types_widgets_3.o azul_types_window_2.o azul_types_font.o azul_types_sensor.o azul_types_time.o azul_types_tray.o azul_types_widgets_4.o azul_types_dom_3.o azul_types_text.o azul_types_str.o azul_types_widgets_5.o azul_types_css_3.o azul_types_callbacks_3.o azul_types_dom_4.o azul_types_widgets_6.o azul_types_error_2.o azul_types_storage_2.o azul_types_xml.o azul_types_css_4.o azul_types_error_3.o azul_types_file.o azul_types_dialog_2.o azul_types_shells_2.o azul_types_window_3.o azul_types_dom_5.o azul_types_component.o azul_types_css_5.o azul_types_widgets_7.o azul_types_db.o azul_types_fluent.o azul_types_gl_2.o azul_types_http.o azul_types_pdf_2.o azul_types_svg_2.o azul_types_font_2.o azul_types_notification.o azul_types_app_2.o azul_types_speech_2.o azul_types_css_6.o azul_types_dom_6.o azul_types_widgets_8.o azul_types_shells_3.o azul_types_gamepad.o azul_types_json.o azul_types_component_2.o
azul_ffi_app.o: azul_ffi_app.f90 azul_types_vec.o azul_types_css.o azul_types_dom.o azul_types_callbacks.o azul_types_dom_2.o azul_types_app.o azul_types_str.o azul_types_error_2.o azul_types_window_3.o azul_types_dom_5.o azul_types_http.o azul_types_app_2.o azul_types_shells_3.o azul_types_json.o azul_types_component_2.o
azul_ffi_audio.o: azul_ffi_audio.f90 azul_types_vec.o azul_types_dom.o azul_types_callbacks.o azul_types_audio.o azul_types_task.o azul_types_str.o azul_types_window_3.o
azul_ffi_biometric.o: azul_ffi_biometric.f90 azul_types_widgets_4.o azul_types_str.o
azul_ffi_callbacks.o: azul_ffi_callbacks.f90 azul_types_vec.o azul_types_option.o azul_types_css.o azul_types_window.o azul_types_dom.o azul_types_callbacks.o azul_types_dom_2.o azul_types_svg.o azul_types_misc.o azul_types_gl.o azul_types_app.o azul_types_image.o azul_types_audio.o azul_types_task.o azul_types_gesture.o azul_types_pdf.o azul_types_callbacks_2.o azul_types_css_2.o azul_types_video.o azul_types_widgets_3.o azul_types_window_2.o azul_types_font.o azul_types_sensor.o azul_types_time.o azul_types_tray.o azul_types_widgets_4.o azul_types_dom_3.o azul_types_text.o azul_types_str.o azul_types_widgets_5.o azul_types_css_3.o azul_types_callbacks_3.o azul_types_dom_4.o azul_types_error_2.o azul_types_dialog_2.o azul_types_window_3.o azul_types_dom_5.o azul_types_css_5.o azul_types_fluent.o azul_types_http.o azul_types_pdf_2.o azul_types_svg_2.o azul_types_font_2.o azul_types_notification.o azul_types_app_2.o azul_types_css_6.o azul_types_dom_6.o azul_types_shells_3.o azul_types_gamepad.o azul_types_json.o
azul_ffi_camera.o: azul_ffi_camera.f90 azul_types_text.o azul_types_str.o
azul_ffi_component.o: azul_ffi_component.f90 azul_types_css.o azul_types_widgets_4.o azul_types_str.o azul_types_component.o azul_types_component_2.o
azul_ffi_css.o: azul_ffi_css.f90 azul_types_vec.o azul_types_option.o azul_types_css.o azul_types_widgets.o azul_types_window.o azul_types_dom.o azul_types_svg.o azul_types_misc.o azul_types_css_2.o azul_types_font.o azul_types_widgets_4.o azul_types_dom_3.o azul_types_text.o azul_types_str.o azul_types_css_3.o azul_types_dom_4.o azul_types_error_2.o azul_types_xml.o azul_types_css_4.o azul_types_window_3.o azul_types_css_5.o azul_types_css_6.o azul_types_dom_6.o azul_types_shells_3.o
azul_ffi_db.o: azul_ffi_db.f90 azul_types_vec.o azul_types_callbacks.o azul_types_task.o azul_types_widgets_4.o azul_types_str.o azul_types_db.o azul_types_http.o azul_types_svg_2.o
azul_ffi_dialog.o: azul_ffi_dialog.f90 azul_types_vec.o azul_types_css.o azul_types_callbacks.o azul_types_svg.o azul_types_dialog.o azul_types_task.o azul_types_str.o azul_types_file.o azul_types_dialog_2.o
azul_ffi_dom.o: azul_ffi_dom.f90 azul_types_vec.o azul_types_option.o azul_types_css.o azul_types_window.o azul_types_dom.o azul_types_callbacks.o azul_types_dom_2.o azul_types_image.o azul_types_css_2.o azul_types_video.o azul_types_widgets_3.o azul_types_window_2.o azul_types_widgets_4.o azul_types_dom_3.o azul_types_text.o azul_types_str.o azul_types_css_3.o azul_types_dom_4.o azul_types_error_2.o azul_types_dialog_2.o azul_types_window_3.o azul_types_dom_5.o azul_types_css_5.o azul_types_fluent.o azul_types_svg_2.o azul_types_speech_2.o azul_types_css_6.o azul_types_dom_6.o azul_types_shells_3.o azul_types_json.o
azul_ffi_error.o: azul_ffi_error.f90 azul_types_vec.o azul_types_css.o azul_types_callbacks.o azul_types_svg.o azul_types_storage.o azul_types_error.o azul_types_app.o azul_types_image.o azul_types_css_2.o azul_types_widgets_3.o azul_types_widgets_4.o azul_types_dom_3.o azul_types_str.o azul_types_css_3.o azul_types_error_2.o azul_types_storage_2.o azul_types_xml.o azul_types_css_4.o azul_types_error_3.o azul_types_file.o azul_types_window_3.o azul_types_css_5.o azul_types_fluent.o azul_types_http.o azul_types_speech_2.o azul_types_dom_6.o azul_types_shells_3.o azul_types_json.o
azul_ffi_file.o: azul_ffi_file.f90 azul_types_vec.o azul_types_callbacks.o azul_types_task.o azul_types_widgets_3.o azul_types_str.o azul_types_error_2.o azul_types_file.o azul_types_window_3.o azul_types_shells_3.o
azul_ffi_fluent.o: azul_ffi_fluent.f90 azul_types_widgets.o azul_types_time.o azul_types_widgets_4.o azul_types_str.o azul_types_css_3.o azul_types_error_2.o azul_types_fluent.o azul_types_shells_3.o
azul_ffi_fmt.o: azul_ffi_fmt.f90 azul_types_str.o azul_types_shells_3.o
azul_ffi_font.o: azul_ffi_font.f90 azul_types_vec.o azul_types_option.o azul_types_font.o azul_types_text.o azul_types_str.o azul_types_font_2.o
azul_ffi_gamepad.o: azul_ffi_gamepad.f90 azul_types_widgets_4.o azul_types_str.o azul_types_gamepad.o
azul_ffi_gesture.o: azul_ffi_gesture.f90 azul_types_gesture.o azul_types_str.o azul_types_gamepad.o
azul_ffi_gl.o: azul_ffi_gl.f90 azul_types_vec.o azul_types_option.o azul_types_css.o azul_types_widgets.o azul_types_gl.o azul_types_image.o azul_types_text.o azul_types_str.o azul_types_gl_2.o azul_types_svg_2.o
azul_ffi_http.o: azul_ffi_http.f90 azul_types_vec.o azul_types_callbacks.o azul_types_task.o azul_types_dom_3.o azul_types_str.o azul_types_error_2.o azul_types_http.o azul_types_speech_2.o azul_types_gamepad.o
azul_ffi_icu.o: azul_ffi_icu.f90 azul_types_widgets_4.o azul_types_str.o
azul_ffi_image.o: azul_ffi_image.f90 azul_types_vec.o azul_types_option.o azul_types_css.o azul_types_widgets.o azul_types_dom.o azul_types_callbacks.o azul_types_dom_2.o azul_types_svg.o azul_types_error.o azul_types_image.o azul_types_task.o azul_types_dom_3.o azul_types_text.o azul_types_str.o azul_types_window_3.o azul_types_gamepad.o
azul_ffi_iroh.o: azul_ffi_iroh.f90 azul_types_vec.o azul_types_option.o azul_types_css_2.o azul_types_str.o azul_types_error_2.o azul_types_http.o azul_types_font_2.o
azul_ffi_json.o: azul_ffi_json.f90 azul_types_option.o azul_types_widgets.o azul_types_str.o azul_types_error_2.o azul_types_json.o
azul_ffi_menu.o: azul_ffi_menu.f90 azul_types_callbacks.o azul_types_dom_2.o azul_types_image.o azul_types_widgets_4.o azul_types_str.o azul_types_json.o
azul_ffi_misc.o: azul_ffi_misc.f90 azul_types_vec.o azul_types_option.o azul_types_misc.o azul_types_str.o azul_types_callbacks_3.o azul_types_error_2.o azul_types_http.o azul_types_svg_2.o azul_types_dom_6.o
azul_ffi_notification.o: azul_ffi_notification.f90 azul_types_callbacks.o azul_types_dom_2.o azul_types_dom_3.o azul_types_str.o azul_types_notification.o
azul_ffi_option.o: azul_ffi_option.f90 azul_types_vec.o azul_types_option.o azul_types_str.o
azul_ffi_pdf.o: azul_ffi_pdf.f90 azul_types_vec.o azul_types_css.o azul_types_widgets.o azul_types_callbacks.o azul_types_svg.o azul_types_misc.o azul_types_image.o azul_types_pdf.o azul_types_font.o azul_types_str.o azul_types_error_2.o azul_types_pdf_2.o azul_types_dom_6.o azul_types_json.o
azul_ffi_screen.o: azul_ffi_screen.f90 azul_types_callbacks.o azul_types_task.o azul_types_video.o azul_types_dom_3.o azul_types_str.o azul_types_json.o
azul_ffi_sensor.o: azul_ffi_sensor.f90 azul_types_option.o azul_types_sensor.o azul_types_str.o
azul_ffi_shells.o: azul_ffi_shells.f90 azul_types_css.o azul_types_callbacks.o azul_types_dom_2.o azul_types_app.o azul_types_shells.o azul_types_video.o azul_types_text.o azul_types_str.o azul_types_widgets_5.o azul_types_dom_4.o azul_types_shells_2.o azul_types_dom_5.o azul_types_dom_6.o azul_types_shells_3.o
azul_ffi_speech.o: azul_ffi_speech.f90 azul_types_vec.o azul_types_widgets.o azul_types_speech.o azul_types_str.o azul_types_speech_2.o
azul_ffi_storage.o: azul_ffi_storage.f90 azul_types_vec.o azul_types_callbacks.o azul_types_storage.o azul_types_str.o azul_types_error_2.o azul_types_storage_2.o azul_types_error_3.o
azul_ffi_str.o: azul_ffi_str.f90 azul_types_vec.o azul_types_str.o
azul_ffi_svg.o: azul_ffi_svg.f90 azul_types_vec.o azul_types_css.o azul_types_widgets.o azul_types_svg.o azul_types_image.o azul_types_text.o azul_types_str.o azul_types_dom_4.o azul_types_error_2.o azul_types_svg_2.o
azul_ffi_task.o: azul_ffi_task.f90 azul_types_callbacks.o azul_types_task.o azul_types_callbacks_2.o azul_types_time.o azul_types_widgets_4.o azul_types_str.o azul_types_json.o
azul_ffi_text.o: azul_ffi_text.f90 azul_types_vec.o azul_types_font.o azul_types_text.o azul_types_str.o
azul_ffi_time.o: azul_ffi_time.f90 azul_types_callbacks.o azul_types_time.o azul_types_str.o
azul_ffi_tray.o: azul_ffi_tray.f90 azul_types_vec.o azul_types_callbacks.o azul_types_dom_2.o azul_types_tray.o azul_types_str.o azul_types_json.o
azul_ffi_url.o: azul_ffi_url.f90 azul_types_callbacks.o azul_types_task.o azul_types_widgets_4.o azul_types_str.o azul_types_window_3.o
azul_ffi_uuid.o: azul_ffi_uuid.f90 azul_types_option.o azul_types_str.o
azul_ffi_vec.o: azul_ffi_vec.f90 azul_types_vec.o azul_types_option.o azul_types_css.o azul_types_widgets.o azul_types_str.o
azul_ffi_video.o: azul_ffi_video.f90 azul_types_vec.o azul_types_dom.o azul_types_callbacks.o azul_types_task.o azul_types_video.o azul_types_str.o azul_types_window_3.o azul_types_svg_2.o
azul_ffi_webtransport.o: azul_ffi_webtransport.f90 azul_types_widgets_4.o azul_types_str.o azul_types_json.o
azul_ffi_widgets.o: azul_ffi_widgets.f90 azul_types_vec.o azul_types_option.o azul_types_css.o azul_types_widgets.o azul_types_dom.o azul_types_callbacks.o azul_types_dom_2.o azul_types_widgets_2.o azul_types_app.o azul_types_image.o azul_types_audio.o azul_types_task.o azul_types_video.o azul_types_widgets_3.o azul_types_widgets_4.o azul_types_dom_3.o azul_types_text.o azul_types_str.o azul_types_widgets_5.o azul_types_css_3.o azul_types_dom_4.o azul_types_widgets_6.o azul_types_css_5.o azul_types_widgets_7.o azul_types_svg_2.o azul_types_dom_6.o azul_types_widgets_8.o azul_types_json.o
azul_ffi_window.o: azul_ffi_window.f90 azul_types_css.o azul_types_widgets.o azul_types_window.o azul_types_callbacks.o azul_types_image.o azul_types_window_2.o azul_types_font.o azul_types_str.o azul_types_css_3.o azul_types_window_3.o azul_types_dom_6.o azul_types_shells_3.o azul_types_json.o
azul_ffi_xml.o: azul_ffi_xml.f90 azul_types_dom_3.o azul_types_str.o azul_types_css_3.o azul_types_dom_4.o azul_types_error_2.o azul_types_xml.o azul_types_css_4.o azul_types_speech_2.o azul_types_json.o
azul_ffi_zip.o: azul_ffi_zip.f90 azul_types_vec.o azul_types_option.o azul_types_str.o
azul_ffi.o: azul_ffi.f90 azul_ffi_app.o azul_ffi_audio.o azul_ffi_biometric.o azul_ffi_callbacks.o azul_ffi_camera.o azul_ffi_component.o azul_ffi_css.o azul_ffi_db.o azul_ffi_dialog.o azul_ffi_dom.o azul_ffi_error.o azul_ffi_file.o azul_ffi_fluent.o azul_ffi_fmt.o azul_ffi_font.o azul_ffi_gamepad.o azul_ffi_gesture.o azul_ffi_gl.o azul_ffi_http.o azul_ffi_icu.o azul_ffi_image.o azul_ffi_iroh.o azul_ffi_json.o azul_ffi_menu.o azul_ffi_misc.o azul_ffi_notification.o azul_ffi_option.o azul_ffi_pdf.o azul_ffi_screen.o azul_ffi_sensor.o azul_ffi_shells.o azul_ffi_speech.o azul_ffi_storage.o azul_ffi_str.o azul_ffi_svg.o azul_ffi_task.o azul_ffi_text.o azul_ffi_time.o azul_ffi_tray.o azul_ffi_url.o azul_ffi_uuid.o azul_ffi_vec.o azul_ffi_video.o azul_ffi_webtransport.o azul_ffi_widgets.o azul_ffi_window.o azul_ffi_xml.o azul_ffi_zip.o
azul_api.o: azul_api.f90 azul_types.o azul_ffi.o
azul_app.o: azul_app.f90 azul_types.o azul_ffi_app.o azul_api.o
azul_audio.o: azul_audio.f90 azul_types.o azul_ffi_audio.o azul_api.o
azul_biometric.o: azul_biometric.f90 azul_types.o azul_ffi_biometric.o azul_api.o
azul_callbacks.o: azul_callbacks.f90 azul_types.o azul_ffi_callbacks.o azul_api.o
azul_camera.o: azul_camera.f90 azul_types.o azul_ffi_camera.o azul_api.o
azul_component.o: azul_component.f90 azul_types.o azul_ffi_component.o azul_api.o
azul_css.o: azul_css.f90 azul_types.o azul_ffi_css.o azul_api.o
azul_db.o: azul_db.f90 azul_types.o azul_ffi_db.o azul_api.o
azul_dialog.o: azul_dialog.f90 azul_types.o azul_ffi_dialog.o azul_api.o
azul_dom.o: azul_dom.f90 azul_types.o azul_ffi_dom.o azul_api.o
azul_error.o: azul_error.f90 azul_types.o azul_ffi_error.o azul_api.o
azul_file.o: azul_file.f90 azul_types.o azul_ffi_file.o azul_api.o
azul_fluent.o: azul_fluent.f90 azul_types.o azul_ffi_fluent.o azul_api.o
azul_fmt.o: azul_fmt.f90 azul_types.o azul_ffi_fmt.o azul_api.o
azul_font.o: azul_font.f90 azul_types.o azul_ffi_font.o azul_api.o
azul_gamepad.o: azul_gamepad.f90 azul_types.o azul_ffi_gamepad.o azul_api.o
azul_gesture.o: azul_gesture.f90 azul_types.o azul_ffi_gesture.o azul_api.o
azul_gl.o: azul_gl.f90 azul_types.o azul_ffi_gl.o azul_api.o
azul_http.o: azul_http.f90 azul_types.o azul_ffi_http.o azul_api.o
azul_icu.o: azul_icu.f90 azul_types.o azul_ffi_icu.o azul_api.o
azul_image.o: azul_image.f90 azul_types.o azul_ffi_image.o azul_api.o
azul_iroh.o: azul_iroh.f90 azul_types.o azul_ffi_iroh.o azul_api.o
azul_json.o: azul_json.f90 azul_types.o azul_ffi_json.o azul_api.o
azul_menu.o: azul_menu.f90 azul_types.o azul_ffi_menu.o azul_api.o
azul_misc.o: azul_misc.f90 azul_types.o azul_ffi_misc.o azul_api.o
azul_notification.o: azul_notification.f90 azul_types.o azul_ffi_notification.o azul_api.o
azul_option.o: azul_option.f90 azul_types.o azul_ffi_option.o azul_api.o
azul_pdf.o: azul_pdf.f90 azul_types.o azul_ffi_pdf.o azul_api.o
azul_screen.o: azul_screen.f90 azul_types.o azul_ffi_screen.o azul_api.o
azul_sensor.o: azul_sensor.f90 azul_types.o azul_ffi_sensor.o azul_api.o
azul_shells.o: azul_shells.f90 azul_types.o azul_ffi_shells.o azul_api.o
azul_speech.o: azul_speech.f90 azul_types.o azul_ffi_speech.o azul_api.o
azul_storage.o: azul_storage.f90 azul_types.o azul_ffi_storage.o azul_api.o
azul_str.o: azul_str.f90 azul_types.o azul_ffi_str.o azul_api.o
azul_svg.o: azul_svg.f90 azul_types.o azul_ffi_svg.o azul_api.o
azul_task.o: azul_task.f90 azul_types.o azul_ffi_task.o azul_api.o
azul_text.o: azul_text.f90 azul_types.o azul_ffi_text.o azul_api.o
azul_time.o: azul_time.f90 azul_types.o azul_ffi_time.o azul_api.o
azul_tray.o: azul_tray.f90 azul_types.o azul_ffi_tray.o azul_api.o
azul_url.o: azul_url.f90 azul_types.o azul_ffi_url.o azul_api.o
azul_uuid.o: azul_uuid.f90 azul_types.o azul_ffi_uuid.o azul_api.o
azul_vec.o: azul_vec.f90 azul_types.o azul_ffi_vec.o azul_api.o
azul_video.o: azul_video.f90 azul_types.o azul_ffi_video.o azul_api.o
azul_webtransport.o: azul_webtransport.f90 azul_types.o azul_ffi_webtransport.o azul_api.o
azul_widgets.o: azul_widgets.f90 azul_types.o azul_ffi_widgets.o azul_api.o
azul_window.o: azul_window.f90 azul_types.o azul_ffi_window.o azul_api.o
azul_xml.o: azul_xml.f90 azul_types.o azul_ffi_xml.o azul_api.o
azul_zip.o: azul_zip.f90 azul_types.o azul_ffi_zip.o azul_api.o
azul.o: azul.f90 azul_types.o azul_ffi.o azul_api.o

$(EXAMPLES:%=%.o): %.o: %.f90 azul.o
	$(FC) $(FFLAGS) -c $<

$(EXAMPLES): %: %.o $(AZUL_OBJS)
	$(FC) $(FFLAGS) $< $(AZUL_OBJS) $(LDFLAGS) $(LIBS) -o $@

run: $(EXE)
	./$(EXE)

clean:
	rm -f *.o *.mod *.smod $(EXAMPLES)

.PHONY: all run clean
