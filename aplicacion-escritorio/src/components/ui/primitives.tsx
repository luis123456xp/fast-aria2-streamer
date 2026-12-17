import * as DialogPrimitive from '@radix-ui/react-dialog'
import { cva, type VariantProps } from 'class-variance-authority'
import { clsx } from 'clsx'
import { twMerge } from 'tailwind-merge'
import { X } from 'lucide-react'
import type { ComponentProps, ReactNode } from 'react'

const variants = cva('button', {
  variants: {
    variant: { primary: 'button-primary', ghost: 'button-ghost', outline: 'button-outline' },
    size: { default: '', icon: 'button-icon', small: 'button-small' },
  },
  defaultVariants: { variant: 'ghost', size: 'default' },
})

export function Button({ variant, size, className, type = 'button', ...props }:
  ComponentProps<'button'> & VariantProps<typeof variants>) {
  return <button className={twMerge(clsx(variants({ variant, size }), className))} type={type} {...props} />
}

export function IconButton({ label, children, ...props }: ComponentProps<typeof Button> & {
  label: string
  children: ReactNode
}) {
  return <Button size="icon" aria-label={label} title={label} {...props}>{children}</Button>
}

export const Dialog = DialogPrimitive.Root
export const DialogTitle = DialogPrimitive.Title

export function DialogContent({ children }: { children: ReactNode }) {
  return <DialogPrimitive.Portal>
    <DialogPrimitive.Overlay className="dialog-overlay" />
    <DialogPrimitive.Content className="dialog-content" aria-describedby={undefined}>
      {children}
      <DialogPrimitive.Close asChild>
        <IconButton className="dialog-close" label="Cerrar configuración"><X size={18} /></IconButton>
      </DialogPrimitive.Close>
    </DialogPrimitive.Content>
  </DialogPrimitive.Portal>
}

