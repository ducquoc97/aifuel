import { cva, type VariantProps } from "class-variance-authority";
import { forwardRef, type ButtonHTMLAttributes } from "react";
import { cn } from "@/lib/utils";

const buttonVariants = cva(
  "inline-flex items-center justify-center gap-1.5 whitespace-nowrap rounded-full text-[12.5px] font-semibold tracking-[-0.004em] transition-colors cursor-pointer active:scale-[0.97] disabled:opacity-50 disabled:cursor-default disabled:pointer-events-none [&_svg]:size-3.5 [&_svg]:shrink-0",
  {
    variants: {
      variant: {
        // Quiet outline: the one default button style on every page.
        default: "border-[0.5px] border-line bg-transparent text-ink hover:bg-ink/[0.06]",
        primary: "text-on-accent bg-accent hover:bg-accent-hover",
        ghost: "text-ink-48 bg-transparent hover:bg-ink/[0.06] hover:text-ink",
        danger: "text-err bg-err-tint hover:bg-err/15",
      },
      size: {
        default: "h-8 px-3.5",
        sm: "h-7 px-3 text-xs",
        icon: "size-8 rounded-lg p-0",
      },
    },
    defaultVariants: { variant: "default", size: "default" },
  },
);

export interface ButtonProps
  extends ButtonHTMLAttributes<HTMLButtonElement>,
    VariantProps<typeof buttonVariants> {}

const Button = forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant, size, type = "button", ...props }, ref) => (
    <button
      ref={ref}
      type={type}
      className={cn(buttonVariants({ variant, size }), className)}
      {...props}
    />
  ),
);
Button.displayName = "Button";

export { Button, buttonVariants };
