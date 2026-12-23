/*
  The picture formats of this PHP. This file takes the place of ImageMagick's coders/coders-list.h,
  so the programs for the other formats (MSL, MVG, SVG, PS, PDF, URL, PICT, TIFF and about 130 more)
  are not in the package at all. A line here brings one back.
*/
#include "coders/coders-private.h"

/* files */
AddMagickCoder(GIF)
#if defined(MAGICKCORE_JPEG_DELEGATE)
  AddMagickCoder(JPEG)
#endif
#if defined(MAGICKCORE_PNG_DELEGATE)
  AddMagickCoder(PNG)
#endif
#if defined(MAGICKCORE_WEBP_DELEGATE)
  AddMagickCoder(WEBP)
#endif
/* pictures made from nothing: newImage, newPseudoImage, a line of text */
AddMagickCoder(CAPTION)
AddMagickCoder(GRADIENT)
AddMagickCoder(LABEL)
AddMagickCoder(NULL)
AddMagickCoder(PATTERN)
AddMagickCoder(PLASMA)
AddMagickCoder(XC)
